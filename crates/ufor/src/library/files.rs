//! Read a local, declarative score library from an explicit configuration path.

use super::{Diagnostic, Entry, Library, State};
use crate::codec::{self, Format};
use crate::envelfo::PreparationLimits;
use crate::error::Error;
use crate::selector::validate_name;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

const MAX_DISCOVERY_ENTRIES: usize = 100_000;

#[derive(Clone, Copy, Debug)]
pub struct FileLimits {
    pub max_files: usize,
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
}

impl Default for FileLimits {
    fn default() -> Self {
        Self {
            max_files: 10_000,
            max_file_bytes: 16 * 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
        }
    }
}

/// Load UTF-8 TOML scores and resolve their references. Python files reserve
/// their address and digest as unavailable entries.
pub fn read(
    config: &Path,
    max_depth: usize,
    files: FileLimits,
    limits: PreparationLimits,
) -> Result<Library, Error> {
    if files.max_files == 0 || files.max_file_bytes == 0 || files.max_total_bytes == 0 {
        return Err(Error::Invalid(
            "library file and byte limits must be positive".into(),
        ));
    }
    let config = absolute(&expand_home(config)?)?;
    let cap = files.max_file_bytes.min(files.max_total_bytes);
    let mut total_bytes = 0;
    let bytes = read_bounded(File::open(&config), cap, &mut total_bytes)
        .map_err(|error| io_error(&config, error))?;
    if bytes.len() as u64 > cap {
        return Err(Error::Limit("library configuration bytes"));
    }
    let text = std::str::from_utf8(&bytes).map_err(|error| Error::Invalid(error.to_string()))?;
    let declarations: Configuration =
        serde_json::from_value(codec::parse_value(text, Format::Toml)?)
            .map_err(|error| Error::Invalid(error.to_string()))?;
    let mut names = BTreeSet::new();
    for declaration in &declarations.libraries {
        validate_name(&declaration.name, false)?;
        if declaration.root.as_os_str().is_empty() || !names.insert(&declaration.name) {
            return Err(Error::Invalid(
                "library roots must be nonempty and names unique".into(),
            ));
        }
    }
    let mut loader = Loader {
        files,
        limits,
        total_bytes,
        diagnostics: Vec::new(),
        entries: Vec::new(),
        found: 0,
    };
    let parent = config
        .parent()
        .expect("absolute configuration file has a parent");
    for declaration in declarations.libraries {
        let root = absolute(&parent.join(expand_home(&declaration.root)?))?;
        if !loader.read_root(&declaration.name, &root, &config) {
            break;
        }
    }
    let mut library = Library::new(loader.entries, max_depth, limits)?;
    loader.diagnostics.append(&mut library.diagnostics);
    library.diagnostics = loader.diagnostics;
    Ok(library)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Configuration {
    #[serde(default)]
    libraries: Vec<Registration>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    name: String,
    root: PathBuf,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Header {
    name: Option<String>,
    tags: Vec<String>,
}

struct Loader {
    files: FileLimits,
    limits: PreparationLimits,
    total_bytes: u64,
    diagnostics: Vec<Diagnostic>,
    entries: Vec<Entry>,
    found: usize,
}

impl Loader {
    fn read_root(&mut self, name: &str, root: &Path, config: &Path) -> bool {
        let identity = format!("{name}:/");
        match fs::symlink_metadata(root) {
            Ok(metadata) if is_link(&metadata) => {
                self.report(identity, "symlink", "linked library root skipped");
                return true;
            }
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                self.report(
                    identity,
                    "io",
                    format!("library root is not a directory: {}", root.display()),
                );
                return true;
            }
            Err(error) => {
                self.report(identity, "io", io_error(root, error).to_string());
                return true;
            }
        }
        let candidates = self.discover(name, root, config);
        self.found += candidates.len();
        for (address, file) in candidates {
            let key = format!("{name}:{address}");
            let mut entry = match Entry::unavailable(
                name.to_owned(),
                address.clone(),
                None,
                None,
                Vec::new(),
            ) {
                Ok(entry) => entry,
                Err(error) => {
                    self.report(key, "invalid", error.to_string());
                    continue;
                }
            };
            let remaining = self.files.max_total_bytes - self.total_bytes;
            let cap = self.files.max_file_bytes.min(remaining);
            let bytes = match read_bounded(open_score(&file), cap, &mut self.total_bytes) {
                Ok(bytes) => bytes,
                Err(error) => {
                    self.reject(entry, "io", io_error(&file, error).to_string());
                    continue;
                }
            };
            if bytes.len() as u64 > cap {
                if remaining <= self.files.max_file_bytes {
                    self.reject(entry, "limit", "score file exceeds max_total_bytes");
                    return false;
                }
                self.reject(entry, "limit", "score file exceeds max_file_bytes");
                continue;
            }
            let digest = format!("{:x}", Sha256::digest(&bytes));
            entry.sha256 = Some(digest.clone());
            if address.ends_with(".py") {
                self.reject(entry, "python", "Python score requires a Python host");
                continue;
            }
            let text = match std::str::from_utf8(&bytes) {
                Ok(text) => text,
                Err(error) => {
                    self.reject(entry, "invalid", error.to_string());
                    continue;
                }
            };
            match codec::parse_score(text, Format::Toml, self.limits).and_then(|score| {
                Entry::new(
                    name.to_owned(),
                    address.clone(),
                    Some(digest.clone()),
                    score,
                )
            }) {
                Ok(entry) => self.entries.push(entry),
                Err(error) => {
                    // Keep valid header fields so an invalid score still participates in selection.
                    if let Ok(with_header) = codec::parse_value(text, Format::Toml)
                        .and_then(|value| {
                            serde_json::from_value::<Header>(value)
                                .map_err(|error| Error::Invalid(error.to_string()))
                        })
                        .and_then(|header| {
                            Entry::unavailable(
                                name.to_owned(),
                                address,
                                Some(digest),
                                header.name,
                                header.tags,
                            )
                        })
                    {
                        entry = with_header;
                    }
                    self.reject(entry, "invalid", error.to_string());
                }
            }
        }
        true
    }

    fn discover(&mut self, name: &str, root: &Path, config: &Path) -> Vec<(String, PathBuf)> {
        let mut pending = vec![root.to_owned()];
        let mut candidates = Vec::new();
        let mut visited = 0;
        let max_files = self.files.max_files.min(self.limits.max_records()) - self.found;
        'walk: while let Some(directory) = pending.pop() {
            let listing = match fs::read_dir(&directory) {
                Ok(listing) => listing,
                Err(error) => {
                    self.report(
                        format!("{name}:/"),
                        "io",
                        io_error(&directory, error).to_string(),
                    );
                    continue;
                }
            };
            let mut children = Vec::new();
            for item in listing {
                visited += 1;
                if visited > MAX_DISCOVERY_ENTRIES {
                    self.report(
                        format!("{name}:/"),
                        "limit",
                        "library discovery exceeds 100000 entries",
                    );
                    break 'walk;
                }
                match item {
                    Ok(item) => children.push(item.path()),
                    Err(error) => self.report(
                        format!("{name}:/"),
                        "io",
                        io_error(&directory, error).to_string(),
                    ),
                }
            }
            children.sort_unstable_by(|a, b| {
                a.file_name()
                    .and_then(|s| s.to_str())
                    .cmp(&b.file_name().and_then(|s| s.to_str()))
            });
            let mut subdirectories = Vec::new();
            for child in children {
                let Some(address) = address(root, &child) else {
                    self.report(
                        format!("{name}:/"),
                        "invalid",
                        "library paths must be UTF-8",
                    );
                    continue;
                };
                match fs::symlink_metadata(&child) {
                    Ok(metadata) if is_link(&metadata) => self.report(
                        format!("{name}:{address}"),
                        "symlink",
                        "linked library entry skipped",
                    ),
                    Ok(metadata) if metadata.is_dir() => subdirectories.push(child),
                    Ok(metadata) if metadata.is_file() && score_path(&child, config) => {
                        if candidates.len() >= max_files {
                            self.report(
                                format!("{name}:/"),
                                "limit",
                                "library exceeds max_files or score entry budget",
                            );
                            break 'walk;
                        }
                        candidates.push((address, child));
                    }
                    Ok(_) => {}
                    Err(error) => self.report(
                        format!("{name}:{address}"),
                        "io",
                        io_error(&child, error).to_string(),
                    ),
                }
            }
            pending.extend(subdirectories.into_iter().rev());
        }
        candidates.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
        candidates
    }

    fn reject(&mut self, mut entry: Entry, code: &'static str, message: impl Into<String>) {
        self.report(entry.key.clone(), code, message);
        entry.state = State::Rejected;
        self.entries.push(entry);
    }

    fn report(&mut self, key: String, code: &'static str, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic {
            key,
            code,
            message: message.into(),
            field: None,
            cycle: Vec::new(),
        });
    }
}

fn open_score(path: &Path) -> io::Result<File> {
    let before = fs::symlink_metadata(path)?;
    if is_link(&before) || !before.is_file() {
        return Err(io::Error::other("score is no longer a regular file"));
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path)?;
    let opened = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (before.dev(), before.ino()) != (opened.dev(), opened.ino()) {
            return Err(io::Error::other("score changed during open"));
        }
    }
    if is_link(&opened) || !opened.is_file() {
        return Err(io::Error::other("score changed during open"));
    }
    Ok(file)
}

fn read_bounded(file: io::Result<File>, limit: u64, total: &mut u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let result = file?.take(limit.saturating_add(1)).read_to_end(&mut bytes);
    *total = total.saturating_add(bytes.len() as u64);
    result?;
    Ok(bytes)
}

fn score_path(file: &Path, config: &Path) -> bool {
    matches!(
        file.extension().and_then(|value| value.to_str()),
        Some("toml" | "py")
    ) && file != config
}

fn address(root: &Path, file: &Path) -> Option<String> {
    let mut address = String::new();
    for component in file.strip_prefix(root).ok()?.iter() {
        address.push('/');
        address.push_str(component.to_str()?);
    }
    Some(address)
}

fn absolute(path: &Path) -> Result<PathBuf, Error> {
    let path = std::path::absolute(path).map_err(|error| io_error(path, error))?;
    let mut absolute = PathBuf::new();
    for component in path.components() {
        if component == Component::ParentDir {
            absolute.pop();
        } else {
            absolute.push(component);
        }
    }
    Ok(absolute)
}

fn expand_home(path: &Path) -> Result<PathBuf, Error> {
    if let Some(rest) = path.to_str().and_then(|text| text.strip_prefix("~/")) {
        #[allow(
            deprecated,
            reason = "Rust 1.85 fixes the Windows lookup but keeps the deprecation"
        )]
        let home = std::env::home_dir();
        return home
            .map(|home| home.join(rest))
            .ok_or_else(|| Error::Invalid("home directory could not be resolved".into()));
    }
    Ok(path.to_owned())
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        if metadata.is_dir() && metadata.file_attributes() & REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

fn io_error(path: &Path, error: io::Error) -> Error {
    Error::Invalid(format!("{}: {error}", path.display()))
}
