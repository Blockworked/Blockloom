//! Include authored files and derived meshes in the same review as their actor bindings.
use super::*;
use std::{collections::BTreeMap, io::Write};

#[derive(Default)]
pub(super) struct Files(BTreeMap<PathBuf, Vec<u8>>);

impl Files {
    pub fn read(dir: &Path) -> Result<Self> {
        let mut files = Self::default();
        let mut pending = vec![
            PathBuf::from("looks.json"),
            PathBuf::from("surfaces.json"),
            PathBuf::from("assets"),
        ];
        let mut remaining = 128 * 1024 * 1024;
        while let Some(name) = pending.pop() {
            let file = dir.join(&name);
            let stat = match file.symlink_metadata() {
                Ok(s) => s,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            if stat.is_dir() {
                for item in file.read_dir()? {
                    let path = name.join(item?.file_name());
                    if path.components().count() > 64 || pending.len() + files.0.len() >= 4096 {
                        return Err("Too many source assets: review a smaller project".into());
                    }
                    pending.push(path);
                }
            } else if stat.is_file() {
                if project::is_scene_asset(&name.to_string_lossy()) {
                    continue;
                }
                if stat.len() > remaining {
                    return Err("Assets exceed 128 MiB: review a smaller project".into());
                }
                remaining -= stat.len();
                files.0.insert(name, fs::read(file)?);
            } else {
                return Err(format!(
                    "External or special file {}: import an ordinary project asset first",
                    name.display()
                )
                .into());
            }
        }
        Ok(files)
    }
    pub fn hash(&self, h: &mut Sha256) {
        for (name, bytes) in &self.0 {
            hash(h, name.as_os_str().as_encoded_bytes());
            hash(h, bytes);
        }
    }
    pub fn write(&self, dir: &Path) -> Result<()> {
        for (name, bytes) in &self.0 {
            let file = dir.join(name);
            if file.try_exists()? && fs::read(&file)? == *bytes {
                continue;
            }
            fs::create_dir_all(file.parent().unwrap())?;
            fs::File::create_new(file)?.write_all(bytes)?;
        }
        Ok(())
    }
}
