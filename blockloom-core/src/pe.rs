//! Setting a Windows program's icon from any system, by editing its
//! resource section. Windows' own calls for it only exist on Windows.

use ico::IconDir;
use std::collections::BTreeMap;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RESOURCE_DIRECTORY: usize = 2;
const SIGNATURE_DIRECTORY: usize = 4;
const SECTION_HEADER: usize = 40;
/// Initialized, readable data.
const RESOURCE_FLAGS: u32 = 0x4000_0040;

/// A resource's type or name. Windows wants names ahead of numbers.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Id {
    Name(Vec<u16>),
    Number(u32),
}

#[derive(Debug, Clone, PartialEq)]
struct Resource {
    data: Vec<u8>,
    codepage: u32,
}

/// Every resource by type, name and language.
type Resources = BTreeMap<(Id, Id, u32), Resource>;

#[derive(Debug, Clone, Copy)]
struct Section {
    header: usize,
    virtual_size: u32,
    address: u32,
    raw_size: u32,
    raw_start: u32,
}

struct Program {
    optional: usize,
    directories: usize,
    section_alignment: u32,
    file_alignment: u32,
    headers_end: usize,
    sections: Vec<Section>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let bytes = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn align(value: u32, to: u32) -> Option<u32> {
    value.checked_next_multiple_of(to.max(1))
}

impl Program {
    fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.get(..2)? != b"MZ" {
            return None;
        }
        let start = u32_at(bytes, 0x3c)? as usize;
        if bytes.get(start..start.checked_add(4)?)? != b"PE\0\0" {
            return None;
        }
        let count = usize::from(u16_at(bytes, start + 6)?);
        let optional = start + 24;
        let table = optional + usize::from(u16_at(bytes, start + 20)?);
        let directories = optional
            + match u16_at(bytes, optional)? {
                0x10b => 96,
                0x20b => 112,
                _ => return None,
            };
        // Both directories edited here have to exist.
        if (u32_at(bytes, directories - 4)? as usize) <= SIGNATURE_DIRECTORY
            || table < directories + (SIGNATURE_DIRECTORY + 1) * 8
        {
            return None;
        }
        let sections = (0..count)
            .map(|index| {
                let header = table + index * SECTION_HEADER;
                Some(Section {
                    header,
                    virtual_size: u32_at(bytes, header + 8)?,
                    address: u32_at(bytes, header + 12)?,
                    raw_size: u32_at(bytes, header + 16)?,
                    raw_start: u32_at(bytes, header + 20)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            optional,
            directories,
            section_alignment: u32_at(bytes, optional + 32)?,
            file_alignment: u32_at(bytes, optional + 36)?,
            headers_end: u32_at(bytes, optional + 60)? as usize,
            sections,
        })
    }

    /// Where the section holding `address` starts in the file, and there.
    fn section_at(&self, address: u32) -> Option<&Section> {
        self.sections.iter().find(|section| {
            let size = section.virtual_size.max(section.raw_size);
            (section.address..section.address.saturating_add(size)).contains(&address)
        })
    }
}

/// Reads the resource tree at `base` in `section`, the section's own bytes.
fn read_resources(section: &[u8], address: u32, base: usize) -> Option<Resources> {
    fn entries(tree: &[u8], at: usize) -> Option<Vec<(Id, u32)>> {
        let count = usize::from(u16_at(tree, at + 12)?) + usize::from(u16_at(tree, at + 14)?);
        (0..count)
            .map(|index| {
                let entry = at + 16 + index * 8;
                let id = u32_at(tree, entry)?;
                let id = if id & 0x8000_0000 == 0 {
                    Id::Number(id)
                } else {
                    let name = (id & 0x7fff_ffff) as usize;
                    let length = usize::from(u16_at(tree, name)?);
                    Id::Name(
                        (0..length)
                            .map(|c| u16_at(tree, name + 2 + c * 2))
                            .collect::<Option<_>>()?,
                    )
                };
                Some((id, u32_at(tree, entry + 4)?))
            })
            .collect()
    }
    let folder =
        |offset: u32| (offset & 0x8000_0000 != 0).then_some((offset & 0x7fff_ffff) as usize);
    let tree = section.get(base..)?;
    let mut found = Resources::new();
    for (kind, names) in entries(tree, 0)? {
        for (name, languages) in entries(tree, folder(names)?)? {
            for (language, data) in entries(tree, folder(languages)?)? {
                let Id::Number(language) = language else {
                    return None;
                };
                let data = data as usize;
                let start = u32_at(tree, data)?.checked_sub(address)? as usize;
                let size = u32_at(tree, data + 4)? as usize;
                found.insert(
                    (kind.clone(), name.clone(), language),
                    Resource {
                        data: section.get(start..start.checked_add(size)?)?.to_vec(),
                        codepage: u32_at(tree, data + 8)?,
                    },
                );
            }
        }
    }
    Some(found)
}

/// Lays `resources` out as the section that will load at `address`.
fn write_resources(resources: &Resources, address: u32) -> Vec<u8> {
    let mut tree: BTreeMap<&Id, BTreeMap<&Id, BTreeMap<u32, &Resource>>> = BTreeMap::new();
    for ((kind, name, language), resource) in resources {
        tree.entry(kind)
            .or_default()
            .entry(name)
            .or_default()
            .insert(*language, resource);
    }
    let folder_size = |entries: usize| 16 + entries * 8;
    // Folders first, then the data entries, then names, then the data.
    let folders = folder_size(tree.len())
        + tree
            .values()
            .map(|names| {
                folder_size(names.len())
                    + names.values().map(|l| folder_size(l.len())).sum::<usize>()
            })
            .sum::<usize>();
    let names_start = folders + resources.len() * 16;
    let mut names_text: Vec<u8> = Vec::new();
    let mut id = |id: &Id| match id {
        Id::Number(number) => *number,
        Id::Name(text) => {
            let at = names_start + names_text.len();
            names_text.extend((text.len() as u16).to_le_bytes());
            names_text.extend(text.iter().flat_map(|c| c.to_le_bytes()));
            0x8000_0000 | at as u32
        }
    };
    let mut out = vec![0; names_start];
    let mut data: Vec<(usize, &Resource)> = Vec::new();
    let mut next_folder = 0;
    let mut open = |out: &mut Vec<u8>, ids: &[&Id]| {
        let at = next_folder;
        next_folder += folder_size(ids.len());
        let named = ids.iter().filter(|i| matches!(i, Id::Name(_))).count();
        out[at + 12..at + 14].copy_from_slice(&(named as u16).to_le_bytes());
        out[at + 14..at + 16].copy_from_slice(&((ids.len() - named) as u16).to_le_bytes());
        for (index, entry) in ids.iter().enumerate() {
            put_u32(out, at + 16 + index * 8, id(entry));
        }
        at + 16
    };
    let kinds = open(&mut out, &tree.keys().copied().collect::<Vec<_>>());
    for (k, names) in tree.values().enumerate() {
        let list = open(&mut out, &names.keys().copied().collect::<Vec<_>>());
        put_u32(
            &mut out,
            kinds + k * 8 + 4,
            0x8000_0000 | (list - 16) as u32,
        );
        for (n, languages) in names.values().enumerate() {
            let ids: Vec<Id> = languages.keys().map(|l| Id::Number(*l)).collect();
            let leaves = open(&mut out, &ids.iter().collect::<Vec<_>>());
            put_u32(
                &mut out,
                list + n * 8 + 4,
                0x8000_0000 | (leaves - 16) as u32,
            );
            for (l, resource) in languages.values().enumerate() {
                let entry = folders + data.len() * 16;
                put_u32(&mut out, leaves + l * 8 + 4, entry as u32);
                data.push((entry, resource));
            }
        }
    }
    out.extend(names_text);
    for (entry, resource) in data {
        out.resize(out.len().next_multiple_of(8), 0);
        let start = address + out.len() as u32;
        put_u32(&mut out, entry, start);
        put_u32(&mut out, entry + 4, resource.data.len() as u32);
        put_u32(&mut out, entry + 8, resource.codepage);
        out.extend(&resource.data);
    }
    out
}

/// Replaces the icons among `resources` with the ones in the `.ico` file.
fn set_icons(resources: &mut Resources, icon: &[u8]) -> Result<(), String> {
    let directory = IconDir::read(std::io::Cursor::new(icon))
        .map_err(|error| format!("couldn't read the Windows icon: {error}"))?;
    resources
        .retain(|(kind, _, _), _| !matches!(kind, Id::Number(RT_ICON) | Id::Number(RT_GROUP_ICON)));
    let count = u16::try_from(directory.entries().len()).map_err(|_| "too many icon sizes")?;
    let mut group = Vec::new();
    for value in [0, 1, count] {
        group.extend_from_slice(&value.to_le_bytes());
    }
    let mut add = |kind, id: u16, data: Vec<u8>| {
        resources.insert(
            (Id::Number(kind), Id::Number(id.into()), 0),
            Resource { data, codepage: 0 },
        );
    };
    for (id, entry) in (1..=count).zip(directory.entries()) {
        // 256 pixels is written as 0.
        let side = |pixels: u32| u8::try_from(pixels).unwrap_or(0);
        group.extend_from_slice(&[side(entry.width()), side(entry.height()), 0, 0]);
        group.extend_from_slice(&1_u16.to_le_bytes());
        group.extend_from_slice(&entry.bits_per_pixel().to_le_bytes());
        group.extend_from_slice(&(entry.data().len() as u32).to_le_bytes());
        group.extend_from_slice(&id.to_le_bytes());
        add(RT_ICON, id, entry.data().to_vec());
    }
    add(RT_GROUP_ICON, 1, group);
    Ok(())
}

/// The program in `bytes` with `icon` (an `.ico` file) as its icon, keeping
/// its other resources. A signature is dropped, since it no longer matches.
pub fn with_icon(mut bytes: Vec<u8>, icon: &[u8]) -> Result<Vec<u8>, String> {
    let bad = || "it isn't a Windows program Blockloom can read".to_string();
    let program = Program::read(&bytes).ok_or_else(bad)?;
    let directory = |index: usize| program.directories + index * 8;

    let signature = directory(SIGNATURE_DIRECTORY);
    let signed_at = u32_at(&bytes, signature).ok_or_else(bad)? as usize;
    if signed_at != 0 && signed_at < bytes.len() {
        bytes.truncate(signed_at);
    }
    bytes[signature..signature + 8].fill(0);

    let old = u32_at(&bytes, directory(RESOURCE_DIRECTORY)).ok_or_else(bad)?;
    let mut resources = Resources::new();
    if old != 0 {
        let section = program.section_at(old).ok_or_else(bad)?;
        let start = section.raw_start as usize;
        let data = bytes
            .get(start..start + section.raw_size as usize)
            .ok_or_else(bad)?;
        resources = read_resources(data, section.address, (old - section.address) as usize)
            .ok_or("its resources can't be read")?;
    }
    set_icons(&mut resources, icon)?;

    // A new section at the end holds them all, so nothing else moves.
    let last = program.sections.last().ok_or_else(bad)?;
    let header = last.header + SECTION_HEADER;
    if header + SECTION_HEADER > program.headers_end
        || bytes
            .get(header..header + SECTION_HEADER)
            .is_none_or(|room| room.iter().any(|b| *b != 0))
    {
        return Err("it has no room for another section".into());
    }
    let too_big = || "it is too large".to_string();
    let address = program
        .sections
        .iter()
        .filter_map(|s| s.address.checked_add(s.virtual_size.max(s.raw_size)))
        .max()
        .and_then(|end| align(end, program.section_alignment))
        .ok_or_else(too_big)?;
    let section = write_resources(&resources, address);
    let size = section.len() as u32;
    let raw_start = u32::try_from(bytes.len())
        .ok()
        .and_then(|end| align(end, program.file_alignment))
        .ok_or_else(too_big)?;
    let raw_size = align(size, program.file_alignment).ok_or_else(too_big)?;
    bytes.resize(raw_start as usize, 0);
    bytes.extend(section);
    bytes.resize((raw_start + raw_size) as usize, 0);

    bytes[header..header + 8].copy_from_slice(b".rsrc\0\0\0");
    for (at, value) in [
        (header + 8, size),
        (header + 12, address),
        (header + 16, raw_size),
        (header + 20, raw_start),
        (header + 36, RESOURCE_FLAGS),
        (directory(RESOURCE_DIRECTORY), address),
        (directory(RESOURCE_DIRECTORY) + 4, size),
        (
            program.optional + 56,
            align(address + size, program.section_alignment).ok_or_else(too_big)?,
        ),
        // Only drivers have their checksum read.
        (program.optional + 64, 0),
    ] {
        put_u32(&mut bytes, at, value);
    }
    let count = program.optional - 18;
    let sections = program.sections.len() as u16 + 1;
    bytes[count..count + 2].copy_from_slice(&sections.to_le_bytes());
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The smallest file laid out as a 64-bit Windows program.
    fn program() -> Vec<u8> {
        let mut bytes = vec![0; 0x400];
        bytes[..2].copy_from_slice(b"MZ");
        put_u32(&mut bytes, 0x3c, 0x40);
        bytes[0x40..0x44].copy_from_slice(b"PE\0\0");
        bytes[0x46] = 1;
        bytes[0x54..0x56].copy_from_slice(&240_u16.to_le_bytes());
        let optional = 0x58;
        bytes[optional..optional + 2].copy_from_slice(&0x20b_u16.to_le_bytes());
        for (at, value) in [
            (32, 0x1000),
            (36, 0x200),
            (56, 0x2000),
            (60, 0x200),
            (108, 16),
        ] {
            put_u32(&mut bytes, optional + at, value);
        }
        let section = optional + 240;
        bytes[section..section + 5].copy_from_slice(b".text");
        for (at, value) in [(8, 0x10), (12, 0x1000), (16, 0x200), (20, 0x200)] {
            put_u32(&mut bytes, section + at, value);
        }
        bytes[0x200..].fill(0x90);
        bytes
    }

    fn resources(bytes: &[u8]) -> Resources {
        let program = Program::read(bytes).unwrap();
        let at = u32_at(bytes, program.directories + 16).unwrap();
        let section = program.section_at(at).unwrap();
        let start = section.raw_start as usize;
        let data = &bytes[start..start + section.raw_size as usize];
        read_resources(data, section.address, (at - section.address) as usize).unwrap()
    }

    fn icon(sizes: &[u32]) -> Vec<u8> {
        let mut directory = IconDir::new(ico::ResourceType::Icon);
        for size in sizes {
            let pixels = vec![7; (size * size * 4) as usize];
            let image = ico::IconImage::from_rgba_data(*size, *size, pixels);
            directory.add_entry(ico::IconDirEntry::encode(&image).unwrap());
        }
        let mut bytes = Vec::new();
        directory.write(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn an_icon_replaces_the_last_one_and_keeps_other_resources() {
        let made = with_icon(program(), &icon(&[16, 256])).unwrap();
        let found = resources(&made);
        assert_eq!(found.len(), 3);
        let group = &found[&(Id::Number(RT_GROUP_ICON), Id::Number(1), 0)].data;
        assert_eq!(&group[..8], [0, 0, 1, 0, 2, 0, 16, 16]);
        assert_eq!(group[20], 0, "256 pixels is written as 0");
        assert_eq!(
            &made[0x200..0x400],
            &program()[0x200..],
            "the code stays put"
        );

        // A version and a named resource, as another tool would add.
        let mut all = found;
        let version = Resource {
            data: b"version".to_vec(),
            codepage: 1252,
        };
        all.insert((Id::Number(16), Id::Number(1), 1033), version.clone());
        let name = Id::Name("CONFIG".encode_utf16().collect());
        all.insert((name.clone(), name.clone(), 0), version.clone());
        let laid_out = write_resources(&all, 0x5000);
        assert_eq!(read_resources(&laid_out, 0x5000, 0).unwrap(), all);

        let again = with_icon(made, &icon(&[32])).unwrap();
        let found = resources(&again);
        assert_eq!(found.len(), 2);
        assert!(found.contains_key(&(Id::Number(RT_ICON), Id::Number(1), 0)));
    }

    #[test]
    fn a_signature_is_dropped_and_other_files_are_refused() {
        let mut signed = program();
        let end = signed.len();
        signed.extend(b"signature");
        put_u32(&mut signed, 0x58 + 112 + 32, end as u32);
        put_u32(&mut signed, 0x58 + 112 + 36, 9);
        let made = with_icon(signed, &icon(&[16])).unwrap();
        assert!(!made.windows(9).any(|w| w == b"signature"));
        for other in [&b"#!/bin/sh"[..], b"MZ", &program()[..0x100]] {
            assert!(with_icon(other.to_vec(), &icon(&[16])).is_err());
        }
    }
}
