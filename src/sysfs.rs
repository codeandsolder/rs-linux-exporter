use crate::collection::CollectionReport;
use crate::runtime::debug_enabled;
use std::path::Path;
use std::str::FromStr;
use std::{fs, io};

pub fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|value| value.trim().to_string())
}

pub fn read_i64(path: &Path) -> Option<i64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

pub fn read_u64(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// A missing optional attribute is not a failed read. Other I/O errors
/// (including permissions and invalid UTF-8) remain visible to the caller.
pub fn read_optional_text(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn read_optional_number<T: FromStr>(path: &Path) -> io::Result<Option<T>>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    read_optional_text(path)?
        .map(|value| {
            value
                .trim()
                .parse::<T>()
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        })
        .transpose()
}

/// Some Linux sysfs attributes print an unsigned 32-bit bit pattern using
/// signed decimal formatting. Accept either representation without sign loss.
pub fn parse_signed_display_u32(value: &str) -> Option<u32> {
    value.parse::<u32>().ok().or_else(|| {
        value
            .parse::<i32>()
            .ok()
            .map(|value| u32::from_ne_bytes(value.to_ne_bytes()))
    })
}

/// Availability policy is separate from parsing: a kernel errno that means
/// "unsupported" must never hide malformed text returned by a successful read.
#[derive(Clone, Copy, Debug)]
pub enum AttributeAvailability<'a> {
    Required,
    Optional(&'a [rustix::io::Errno]),
}

impl AttributeAvailability<'_> {
    fn is_absent(self, error: &io::Error) -> bool {
        match self {
            Self::Required => false,
            Self::Optional(errnos) => {
                error.kind() == io::ErrorKind::NotFound
                    || errnos
                        .iter()
                        .any(|errno| error.raw_os_error() == Some(errno.raw_os_error()))
            }
        }
    }
}

pub fn observe_attribute<T>(
    path: &Path,
    availability: AttributeAvailability<'_>,
    parse: impl FnOnce(&str) -> Option<T>,
    report: &mut CollectionReport,
) -> Option<T> {
    let result = match fs::read_to_string(path) {
        Ok(value) => parse(value.trim())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "malformed sysfs attribute")),
        Err(error) => {
            if availability.is_absent(&error) {
                return None;
            }
            Err(error)
        }
    };
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            report.record_error();
            if debug_enabled() {
                eprintln!("attribute {}: {error}", path.display());
            }
            None
        }
    }
}

/// Iterate discovered entries without treating a failed readdir as absence.
pub fn scan_entries(
    entries: fs::ReadDir,
    mut visit: impl FnMut(fs::DirEntry, &mut CollectionReport),
) -> CollectionReport {
    let mut report = CollectionReport::success();
    for entry in entries {
        match entry {
            Ok(entry) => visit(entry, &mut report),
            Err(error) => {
                report.record_error();
                if debug_enabled() {
                    eprintln!("sysfs directory entry: {error}");
                }
            }
        }
    }
    report
}

/// Enumerate a sysfs class, preserving discovery failures and the exact
/// identity of each valid UTF-8 entry. Unsupported classes may be absent.
pub fn scan_named_directory(
    root: &Path,
    availability: AttributeAvailability<'_>,
    mut visit: impl FnMut(&str, &Path, &mut CollectionReport),
) -> CollectionReport {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if availability.is_absent(&error) => return CollectionReport::success(),
        Err(error) => {
            if debug_enabled() {
                eprintln!("directory {}: {error}", root.display());
            }
            return CollectionReport::error();
        }
    };
    scan_entries(entries, |entry, report| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            report.record_error();
            return;
        };
        visit(name, &entry.path(), report);
    })
}

/// Recognize sysfs names such as `cpu0` and `thermal_zone7` without accepting
/// a bare prefix or arbitrary suffixes.
pub fn numbered_name(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn reads_trimmed_text_and_integers() {
        let dir = TempDir::new().unwrap();
        let text = dir.path().join("text");
        let signed = dir.path().join("signed");
        let unsigned = dir.path().join("unsigned");
        fs::write(&text, "  hello  \n").unwrap();
        fs::write(&signed, "-42\n").unwrap();
        fs::write(&unsigned, "42\n").unwrap();

        assert_eq!(read_trimmed(&text), Some("hello".to_string()));
        assert_eq!(read_i64(&signed), Some(-42));
        assert_eq!(read_u64(&unsigned), Some(42));
    }

    #[test]
    fn optional_read_distinguishes_missing_invalid_and_io_failure() {
        let dir = TempDir::new().unwrap();
        let file = dir.path().join("value");
        assert_eq!(read_optional_number::<u64>(&file).unwrap(), None);
        fs::write(&file, "bad").unwrap();
        assert_eq!(
            read_optional_number::<u64>(&file).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        fs::write(&file, "42").unwrap();
        assert_eq!(read_optional_number::<u64>(&file).unwrap(), Some(42));
        assert!(read_optional_text(dir.path()).is_err());
    }

    #[test]
    fn observation_policy_never_hides_invalid_returned_data() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("value");
        let mut report = CollectionReport::success();
        let optional = AttributeAvailability::Optional(&[rustix::io::Errno::INVAL]);
        let parse = |value: &str| value.parse::<u64>().ok();
        assert_eq!(observe_attribute(&path, optional, parse, &mut report), None);
        assert!(report.is_success());
        assert_eq!(
            observe_attribute(&path, AttributeAvailability::Required, parse, &mut report),
            None
        );
        fs::write(&path, "invalid").unwrap();
        assert_eq!(observe_attribute(&path, optional, parse, &mut report), None);
        fs::write(&path, "7").unwrap();
        assert_eq!(
            observe_attribute(&path, optional, parse, &mut report),
            Some(7)
        );
        assert_eq!(report.error_count(), 2);
    }

    #[test]
    fn named_directory_distinguishes_absence_and_failed_discovery() {
        use std::os::unix::ffi::OsStringExt;
        // Linux tmpfs accepts arbitrary non-NUL filename bytes, unlike ZFS
        // datasets with utf8only=on. Exercise real directory enumeration.
        let dir = TempDir::new_in("/dev/shm").unwrap();
        let absent = dir.path().join("absent");
        let visit = |_: &str, _: &Path, _: &mut CollectionReport| panic!("unexpected entry");
        assert!(
            scan_named_directory(&absent, AttributeAvailability::Optional(&[]), visit).is_success()
        );
        assert!(
            !scan_named_directory(&absent, AttributeAvailability::Required, visit).is_success()
        );
        fs::write(&absent, "not a directory").unwrap();
        assert!(
            !scan_named_directory(&absent, AttributeAvailability::Optional(&[]), visit)
                .is_success()
        );
        fs::create_dir(dir.path().join(std::ffi::OsString::from_vec(vec![0xff]))).unwrap();
        let mut names = Vec::new();
        let report =
            scan_named_directory(dir.path(), AttributeAvailability::Required, |name, _, _| {
                names.push(name.to_owned());
            });
        assert_eq!(names, ["absent"]);
        assert_eq!(report.error_count(), 1);
    }

    #[test]
    fn numbered_sysfs_names_require_a_nonempty_numeric_suffix() {
        assert!(numbered_name("cpu7", "cpu"));
        for name in ["cpu", "cpufreq", "cpu7a", "cpu-1", "cpu+1"] {
            assert!(!numbered_name(name, "cpu"));
        }
    }

    #[test]
    fn invalid_or_missing_values_are_absent() {
        let dir = TempDir::new().unwrap();
        let invalid = dir.path().join("invalid");
        fs::write(&invalid, "not-a-number\n").unwrap();

        assert_eq!(read_i64(&invalid), None);
        assert_eq!(read_u64(&invalid), None);
        let missing = dir.path().join("missing");
        assert_eq!(read_trimmed(&missing), None);
        assert_eq!(read_i64(&missing), None);
        assert_eq!(read_u64(&missing), None);
        fs::write(&invalid, "-1\n").unwrap();
        assert_eq!(read_u64(&invalid), None);
    }
}
