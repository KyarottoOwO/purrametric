//! The `.vstpreset` container, so that other programs can open saved plugin settings.
//! Layout from the SDK's `vstpresetfile.cpp`.

use std::ffi::c_char;

use anyhow::{Context, Result, ensure};

const MAGIC: &[u8; 4] = b"VST3";
const LIST_MAGIC: &[u8; 4] = b"List";
const COMPONENT: &[u8; 4] = b"Comp";
const CONTROLLER: &[u8; 4] = b"Cont";
const VERSION: i32 = 1;
const CLASS_ID_BYTES: usize = 32;
const HEADER_BYTES: usize = 4 + 4 + CLASS_ID_BYTES + 8;
const ENTRY_BYTES: usize = 4 + 8 + 8;

#[derive(Debug, Default, PartialEq)]
pub struct Parts<'a> {
    pub component: &'a [u8],
    pub controller: &'a [u8],
}

/// Windows stores the start of a class id like a GUID, so its text has these bytes swapped.
pub fn class_id_text(class_id: &[c_char; 16]) -> String {
    const ORDER: [usize; 16] = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
    let hex = |index: &usize| format!("{:02X}", class_id[*index] as u8);
    ORDER.iter().map(hex).collect()
}

pub fn write(class_id: &str, parts: &Parts) -> Vec<u8> {
    let entries = [(COMPONENT, parts.component), (CONTROLLER, parts.controller)];
    let list_at = HEADER_BYTES + parts.component.len() + parts.controller.len();
    let mut file = Vec::with_capacity(list_at + 8 + entries.len() * ENTRY_BYTES);
    file.extend_from_slice(MAGIC);
    file.extend_from_slice(&VERSION.to_le_bytes());
    file.extend_from_slice(class_id.as_bytes());
    file.extend_from_slice(&(list_at as i64).to_le_bytes());
    file.extend_from_slice(parts.component);
    file.extend_from_slice(parts.controller);
    file.extend_from_slice(LIST_MAGIC);
    file.extend_from_slice(&(entries.len() as i32).to_le_bytes());
    let mut at = HEADER_BYTES;
    for (id, contents) in entries {
        file.extend_from_slice(id);
        file.extend_from_slice(&(at as i64).to_le_bytes());
        file.extend_from_slice(&(contents.len() as i64).to_le_bytes());
        at += contents.len();
    }
    file
}

pub fn read<'a>(file: &'a [u8], class_id: &str) -> Result<Parts<'a>> {
    ensure!(file.starts_with(MAGIC), "These aren't plugin settings.");
    ensure!(
        slice(file, 8, CLASS_ID_BYTES)? == class_id.as_bytes(),
        "These settings belong to another plugin."
    );
    let list_at = offset(file, 8 + CLASS_ID_BYTES)?;
    let head = slice(file, list_at, 8)?;
    ensure!(head.starts_with(LIST_MAGIC), "These settings are damaged.");
    let count = u32::from_le_bytes(head[4..].try_into()?) as usize;
    let entries = file[list_at + 8..].as_chunks::<ENTRY_BYTES>().0;
    let mut parts = Parts::default();
    for entry in entries.iter().take(count) {
        let contents = slice(file, offset(entry, 4)?, offset(entry, 12)?);
        match entry[..4].try_into()? {
            COMPONENT => parts.component = contents?,
            CONTROLLER => parts.controller = contents?,
            _ => {}
        }
    }
    Ok(parts)
}

fn slice(bytes: &[u8], at: usize, length: usize) -> Result<&[u8]> {
    at.checked_add(length)
        .and_then(|end| bytes.get(at..end))
        .context("These settings are cut off.")
}

fn offset(bytes: &[u8], at: usize) -> Result<usize> {
    let value = i64::from_le_bytes(slice(bytes, at, 8)?.try_into()?);
    usize::try_from(value).context("These settings are damaged.")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "ABCDEF019182FAEB5A6C697545717532";

    #[test]
    fn both_parts_come_back() {
        let parts = Parts {
            component: b"component",
            controller: b"",
        };
        let file = write(ID, &parts);
        assert_eq!(read(&file, ID).unwrap(), parts);
        assert!(read(&file, &ID.replace('A', "B")).is_err());
    }

    #[test]
    fn damaged_files_are_refused_without_a_panic() {
        let parts = Parts {
            component: b"component",
            controller: b"controller",
        };
        let file = write(ID, &parts);
        for length in 0..file.len() {
            let _ = read(&file[..length], ID);
        }
        for at in 0..file.len() {
            let mut file = file.clone();
            file[at] ^= 0xff;
            let _ = read(&file, ID);
        }
    }
}
