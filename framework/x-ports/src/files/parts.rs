//! The names of part files, and the check of them that every implementation makes the same way
//! (decision X-34): `write_from` and `promote` take `<target>.x-part` in the target's directory
//! and no other path.

use x_core::Failure;

use super::failures::FILE_PATH_INVALID;

/// The end of a part file's name, after its target's.
pub const PART_SUFFIX: &str = ".x-part";

/// The part file of `target`: its path with [`PART_SUFFIX`] after it, so in the same directory.
pub fn part_of(target: &str) -> String {
    format!("{target}{PART_SUFFIX}")
}

/// The name of the file a path ends in: after the last separator.
fn last_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// `part` as a path that may be a part file: one that is no path (empty, with a NUL) or does
/// not end in [`PART_SUFFIX`] after a name of a target is `file_path_invalid`. The target itself
/// is never one: it does not end in the suffix.
pub fn checked_part(part: &str) -> Result<&str, Failure> {
    if part.is_empty() || part.contains('\0') {
        return Err(
            FILE_PATH_INVALID.failure(format!("{part:?} is no path: it is empty or holds a NUL"))
        );
    }
    let named = last_name(part)
        .strip_suffix(PART_SUFFIX)
        .is_some_and(|target_name| !target_name.is_empty());
    if !named {
        return Err(FILE_PATH_INVALID.failure(format!(
            "{part} is no part file: it is `<target>{PART_SUFFIX}` with a name of a target"
        )));
    }

    Ok(part)
}

/// `part` and `target` as a pair a promotion takes: `part` is [`part_of`] `target`, letter for
/// letter (case too), so it lies in the target's directory and is the target's own part and
/// nobody else's, and `target` does not end in [`PART_SUFFIX`] in any case.
pub fn checked_promotion<'a>(
    part: &'a str,
    target: &'a str,
) -> Result<(&'a str, &'a str), Failure> {
    if target.is_empty() || target.contains('\0') {
        return Err(
            FILE_PATH_INVALID.failure(format!("{target:?} is no path: it is empty or holds a NUL"))
        );
    }
    // A target that is itself named like a part, in any letters, is no target: a promotion
    // would make a part of a part, or a part where the file system tells two cases apart.
    if last_name(target)
        .to_ascii_lowercase()
        .ends_with(PART_SUFFIX)
    {
        return Err(FILE_PATH_INVALID.failure(format!(
            "{target} is named like a part file, which no promotion makes a target"
        )));
    }
    checked_part(part)?;
    if part != part_of(target) {
        return Err(FILE_PATH_INVALID.failure(format!(
            "{part} is not the part file of {target}, which is {}",
            part_of(target)
        )));
    }

    Ok((part, target))
}
