//! Packs that were cut short, damaged, or made by someone who means harm.

mod common;

use blockloom_geometry::bake::Settings;
use blockloom_geometry::cut::{Cut, covers};
use blockloom_geometry::pack::{self, START};
use common::*;
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::sync::LazyLock;

static PACK: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let settings = Settings {
        cluster: 64,
        ..Settings::default()
    };
    fresh(&boulder(48), &settings)
});

fn split(file: &[u8]) -> (Vec<u8>, &[u8]) {
    let end = pack::read_start(file).unwrap() as usize;
    let mut raw = Vec::new();
    DeflateDecoder::new(&file[START..end])
        .read_to_end(&mut raw)
        .unwrap();
    (raw, &file[end..])
}

/// A head with whatever is in `raw`, and every digest right.
fn join(raw: &[u8], pages: &[u8]) -> Vec<u8> {
    let mut squeezed = DeflateEncoder::new(Vec::new(), Compression::default());
    squeezed.write_all(raw).unwrap();
    let squeezed = squeezed.finish().unwrap();
    let mut out = PACK[..12].to_vec();
    out.extend((squeezed.len() as u64).to_le_bytes());
    out.extend((raw.len() as u64).to_le_bytes());
    out.extend(Sha256::digest(&squeezed));
    out.extend(squeezed);
    out.extend(pages);
    out
}

/// Opens it as the player does. What gets through has to be safe to draw.
fn try_it(file: &[u8], dice: &mut Dice) -> Result<(), String> {
    let end = pack::read_start(file)? as usize;
    let head = pack::read_head(file.get(..end).ok_or("short")?, file.len() as u64)?;
    for page in 0..head.pages.len() as u32 {
        let row = head.pages[page as usize];
        let bytes = file.get(row.at as usize..row.at as usize + row.stored as usize);
        for cluster in pack::read_page(&head, page, bytes.ok_or("short")?)? {
            assert!(
                cluster
                    .indices
                    .iter()
                    .all(|&i| (i as usize) < cluster.corners.len())
            );
        }
    }
    let mut cut = Cut::coarsest(&head.graph);
    for _ in 0..200 {
        let group = dice.below(head.graph.groups.len().max(1)) as u32;
        if (group as usize) < head.graph.groups.len() {
            cut.open(&head.graph, group);
        }
    }
    let open: Vec<u32> = cut.opened().collect();
    covers(&head.graph, &open, &cut.drawn(&head.graph)).expect("any cut of it covers");
    Ok(())
}

#[test]
fn a_good_one_opens() {
    try_it(&PACK, &mut Dice(1)).unwrap();
    let (raw, pages) = split(&PACK);
    assert!(join(&raw, pages).len() > START);
    try_it(&join(&raw, pages), &mut Dice(1)).unwrap();
}

#[test]
fn any_changed_or_missing_byte_is_noticed() {
    let mut dice = Dice(5);
    for _ in 0..400 {
        let mut file = PACK.clone();
        let at = dice.below(file.len());
        file[at] ^= 1 << dice.below(8);
        assert!(try_it(&file, &mut dice).is_err(), "byte {at}");
    }
    for _ in 0..100 {
        let end = dice.below(PACK.len());
        assert!(try_it(&PACK[..end], &mut dice).is_err(), "cut at {end}");
    }
}

#[test]
fn a_head_made_up_to_do_harm_does_none() {
    let (raw, pages) = split(&PACK);
    let words = u32::from_le_bytes(raw[..4].try_into().unwrap()) as usize + 4;
    let mut dice = Dice(77);
    let mut through = 0;
    for round in 0..6000 {
        let mut bad = raw.clone();
        for _ in 0..1 + dice.below(3) {
            // The numbers, where the harm could be done.
            let at = words + dice.below((bad.len() - words) / 4 - 1) * 4;
            let value = match round % 5 {
                0 => u32::MAX,
                1 => dice.below(1 << 20) as u32,
                2 => dice.below(200) as u32,
                3 => 0x7fc0_0000,
                _ => u32::from_le_bytes(bad[at..at + 4].try_into().unwrap()).wrapping_add(1),
            };
            bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        through += try_it(&join(&bad, pages), &mut dice).is_ok() as usize;
    }
    println!("{through} of 6000 opened and were safe to draw");
}

#[test]
fn a_page_from_another_place_is_turned_away() {
    let file = &PACK[..];
    let end = pack::read_start(file).unwrap() as usize;
    let head = pack::read_head(&file[..end], file.len() as u64).unwrap();
    let bytes = |page: usize| {
        let row = head.pages[page];
        &file[row.at as usize..][..row.stored as usize]
    };
    for page in 1..head.pages.len() {
        assert!(pack::read_page(&head, page as u32, bytes(page - 1)).is_err());
        assert!(pack::read_page(&head, page as u32, bytes(page)).is_ok());
    }
}
