//! Where a dex file assembled at run time is kept on Android 7, which only
//! loads one from a file (`DexClassLoader`; Android 8 and later take the
//! bytes, see [`classes`](super::classes)). System-free, so it's tested on
//! every host.
//!
//! `DexClassLoader` takes the dex file's path and an `optimizedDirectory`,
//! and Android 7's runtime writes its compiled form of the dex there under
//! the dex's own file name (`DexPathList.optimizedPathFor`: the name, its
//! suffix made `.dex`). With the dex in that same directory the output is
//! the input: the runtime creates its output empty, `dex2oat` reads an empty
//! dex and fails, the runtime removes the output it couldn't make, and then
//! has no dex left to fall back on. So the two are kept apart, both under the
//! app's code cache (`Context.getCodeCacheDir()`, which backups leave out and
//! Android empties when the app or the system is updated):
//!
//! ```text
//! code_cache/stipple/classes.dex        the dex
//! code_cache/stipple/opt/classes.dex    the runtime's compiled form of it
//! ```

use std::io;

/// Where a dex file and the runtime's output for it go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    /// The dex file's path.
    pub(crate) dex: String,
    /// `DexClassLoader`'s `optimizedDirectory`: never the dex file's own.
    pub(crate) optimized: String,
}

/// Where the dex file `name` (`classes`, `network`) goes under the app's
/// code cache directory.
pub(crate) fn place(code_cache: &str, name: &str) -> Place {
    let dir = format!("{}/stipple", code_cache.trim_end_matches('/'));
    Place {
        dex: format!("{dir}/{name}.dex"),
        optimized: format!("{dir}/opt"),
    }
}

impl Place {
    /// Make the two directories and put `bytes` in the dex file. Returns
    /// whether it wrote: a file that already holds `bytes` (every start but
    /// the first) is left alone, and a new one is written beside it and
    /// renamed over it, so another process of the app that has the file open
    /// never sees half of one.
    pub(crate) fn store(&self, bytes: &[u8]) -> io::Result<bool> {
        if let Some((dir, _)) = self.dex.rsplit_once('/') {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::create_dir_all(&self.optimized)?;
        if std::fs::read(&self.dex).is_ok_and(|have| have == bytes) {
            return Ok(false);
        }
        let new = format!("{}.{}", self.dex, std::process::id());
        std::fs::write(&new, bytes)
            .and_then(|()| std::fs::rename(&new, &self.dex))
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&new);
            })?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Android 7's `DexPathList.optimizedPathFor`: where the runtime writes
    /// its output for the dex file `dex`, given `optimizedDirectory`.
    fn optimized_path_for(dex: &str, optimized_directory: &str) -> String {
        let name = dex.rsplit('/').next().unwrap_or(dex);
        if name.ends_with(".dex") {
            return format!("{optimized_directory}/{name}");
        }
        let stem = name.rfind('.').map_or(name, |dot| &name[..dot]);
        format!("{optimized_directory}/{stem}.dex")
    }

    #[test]
    fn the_runtimes_output_is_not_the_dex_file() {
        for name in ["classes", "network"] {
            let place = place("/data/user/0/app/code_cache", name);
            assert_eq!(
                place.dex,
                format!("/data/user/0/app/code_cache/stipple/{name}.dex")
            );
            assert_ne!(optimized_path_for(&place.dex, &place.optimized), place.dex);
        }
        // What went wrong before: the dex's own directory as the output's.
        let dex = "/data/user/0/app/files/stipple-classes.dex";
        assert_eq!(optimized_path_for(dex, "/data/user/0/app/files"), dex);
        // The suffix is made `.dex`, so another one beside it is no way out.
        assert_eq!(optimized_path_for("/d/classes.jar", "/d"), "/d/classes.dex");
        assert_eq!(optimized_path_for("/d/classes", "/d"), "/d/classes.dex");
    }

    #[test]
    fn two_dex_files_dont_share_an_output() {
        let (a, b) = (place("/c", "classes"), place("/c/", "network"));
        assert_eq!(a.optimized, b.optimized);
        assert_ne!(
            optimized_path_for(&a.dex, &a.optimized),
            optimized_path_for(&b.dex, &b.optimized)
        );
    }

    #[test]
    fn store_writes_once_and_replaces_whole() {
        let base = std::env::temp_dir().join(format!("stipple-dex-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let place = place(base.to_str().unwrap(), "classes");
        // The code cache itself needn't exist yet.
        assert!(place.store(b"dex\n035").unwrap());
        assert_eq!(std::fs::read(&place.dex).unwrap(), b"dex\n035");
        assert!(std::fs::metadata(&place.optimized).unwrap().is_dir());
        // The same bytes again: nothing to write.
        assert!(!place.store(b"dex\n035").unwrap());
        // Another build's: replaced, with nothing left beside it.
        assert!(place.store(b"dex\n037 longer").unwrap());
        assert_eq!(std::fs::read(&place.dex).unwrap(), b"dex\n037 longer");
        let mut names: Vec<_> = std::fs::read_dir(base.join("stipple"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["classes.dex", "opt"]);
        // The output directory is empty: the runtime's to fill.
        assert_eq!(std::fs::read_dir(&place.optimized).unwrap().count(), 0);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn store_reports_a_directory_it_cant_make() {
        let base = std::env::temp_dir().join(format!("stipple-dex-file-no-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        // A file where the code cache should be.
        std::fs::write(&base, b"").unwrap();
        assert!(
            place(base.to_str().unwrap(), "classes")
                .store(b"dex")
                .is_err()
        );
        std::fs::remove_file(&base).unwrap();
    }
}
