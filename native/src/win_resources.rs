//! The Windows resources built into the app's exe (`build.rs`): its icon, so Explorer, the taskbar and the installer's
//! shortcuts show Task Proxy's icon rather than the generic one, and its version information, which names it
//! "Task Proxy" in Task Manager and the taskbar. Written as a `.res` file, which MSVC's linker takes as it is, so no
//! resource compiler is needed. Shared with `build.rs` (`#[path]`), and tested here.

/// The icon's resource id, which the window loads its icon from (`winit_window.rs`).
pub const ICON_ID: u16 = 1;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const LANGUAGE: u16 = 0x0409;

/// What the version information says.
pub struct VersionInfo<'a> {
    pub version: &'a str,
    pub product: &'a str,
    pub company: &'a str,
    pub copyright: &'a str,
    pub description: &'a str,
    pub file_name: &'a str,
}

fn pad(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn u16s(out: &mut Vec<u8>, text: &str) {
    for unit in text.encode_utf16().chain(std::iter::once(0)) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

/// One resource: its header, then its data, each to a 4-byte boundary.
fn resource(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
    let mut header = Vec::new();
    header.extend_from_slice(&(data.len() as u32).to_le_bytes());
    header.extend_from_slice(&0u32.to_le_bytes()); // header size, set below
    header.extend_from_slice(&[0xFF, 0xFF]);
    header.extend_from_slice(&kind.to_le_bytes());
    header.extend_from_slice(&[0xFF, 0xFF]);
    header.extend_from_slice(&id.to_le_bytes());
    pad(&mut header);
    header.extend_from_slice(&0u32.to_le_bytes()); // data version
    header.extend_from_slice(&flags.to_le_bytes());
    header.extend_from_slice(&LANGUAGE.to_le_bytes());
    header.extend_from_slice(&0u32.to_le_bytes()); // version
    header.extend_from_slice(&0u32.to_le_bytes()); // characteristics
    let size = header.len() as u32;
    header[4..8].copy_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(data);
    pad(out);
}

/// An image of an `.ico` file: its directory entry's first 12 bytes (size, colours, planes, bits, length) and its
/// bytes.
type IcoImage<'a> = ([u8; 12], &'a [u8]);

/// The images of an `.ico` file: each one's directory entry's first 12 bytes (size, colours, planes, bits, length)
/// and its bytes.
fn ico_images(ico: &[u8]) -> Result<Vec<IcoImage<'_>>, String> {
    let read16 = |at: usize| ico.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let read32 = |at: usize| ico.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if read16(0) != Some(0) || read16(2) != Some(1) {
        return Err(String::from("The icon is not an .ico file."));
    }
    let count = read16(4).ok_or("The icon is cut short.")? as usize;
    if count == 0 {
        return Err(String::from("The icon has no images."));
    }
    let mut images = Vec::new();
    for index in 0..count {
        let entry = 6 + index * 16;
        let head: [u8; 12] = ico
            .get(entry..entry + 12)
            .ok_or("The icon is cut short.")?
            .try_into()
            .map_err(|_| "The icon is cut short.")?;
        let length = read32(entry + 8).ok_or("The icon is cut short.")? as usize;
        let offset = read32(entry + 12).ok_or("The icon is cut short.")? as usize;
        let bytes = ico.get(offset..offset + length).ok_or("An image of the icon is cut short.")?;
        images.push((head, bytes));
    }
    Ok(images)
}

/// A version information block: its key, value and children (`VS_VERSIONINFO` and what it holds).
fn block(key: &str, kind: u16, value_length: u16, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0, 0];
    out.extend_from_slice(&value_length.to_le_bytes());
    out.extend_from_slice(&kind.to_le_bytes());
    u16s(&mut out, key);
    pad(&mut out);
    out.extend_from_slice(value);
    for child in children {
        pad(&mut out);
        out.extend_from_slice(child);
    }
    let length = out.len() as u16;
    out[0..2].copy_from_slice(&length.to_le_bytes());
    out
}

fn version_numbers(version: &str) -> [u16; 4] {
    let mut numbers = [0u16; 4];
    for (slot, part) in numbers.iter_mut().zip(version.split(['.', '-', '+'])) {
        *slot = part.parse().unwrap_or(0);
    }
    numbers
}

fn version_block(info: &VersionInfo) -> Vec<u8> {
    let [a, b, c, d] = version_numbers(info.version);
    let ms = ((a as u32) << 16) | b as u32;
    let ls = ((c as u32) << 16) | d as u32;
    let mut fixed = Vec::new();
    for word in [0xFEEF04BDu32, 0x0001_0000, ms, ls, ms, ls, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0] {
        fixed.extend_from_slice(&word.to_le_bytes());
    }
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", info.company),
        ("FileDescription", info.description),
        ("FileVersion", info.version),
        ("InternalName", info.product),
        ("LegalCopyright", info.copyright),
        ("OriginalFilename", info.file_name),
        ("ProductName", info.product),
        ("ProductVersion", info.version),
    ]
    .iter()
    .map(|(key, text)| {
        let mut value = Vec::new();
        u16s(&mut value, text);
        block(key, 1, (text.encode_utf16().count() + 1) as u16, &value, &[])
    })
    .collect();
    let table = block("040904B0", 1, 0, &[], &strings);
    let string_info = block("StringFileInfo", 1, 0, &[], &[table]);
    let translation = block("Translation", 0, 4, &[0x09, 0x04, 0xB0, 0x04], &[]);
    let var_info = block("VarFileInfo", 1, 0, &[], &[translation]);
    block("VS_VERSION_INFO", 0, fixed.len() as u16, &fixed, &[string_info, var_info])
}

/// The `.res` file: the `.ico`'s images as the icon `ICON_ID`, and the version information.
pub fn res_file(ico: &[u8], info: &VersionInfo) -> Result<Vec<u8>, String> {
    let images = ico_images(ico)?;
    let mut out = Vec::new();
    // A .res file starts with an empty resource
    out.extend_from_slice(&[0, 0, 0, 0, 0x20, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
    out.extend_from_slice(&[0; 16]);
    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(images.len() as u16).to_le_bytes());
    for (index, (head, bytes)) in images.iter().enumerate() {
        let id = index as u16 + 1;
        resource(&mut out, RT_ICON, id, 0x1010, bytes);
        let mut head = *head;
        // (A PNG image's entry often says 0 planes; resource compilers write 1, as Windows expects)
        if head[4..6] == [0, 0] {
            head[4] = 1;
        }
        group.extend_from_slice(&head);
        group.extend_from_slice(&id.to_le_bytes());
    }
    resource(&mut out, RT_GROUP_ICON, ICON_ID, 0x1030, &group);
    resource(&mut out, RT_VERSION, 1, 0x0030, &version_block(info));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> VersionInfo<'static> {
        VersionInfo {
            version: "2.3.4",
            product: "Task Proxy",
            company: "Stoic Dreams",
            copyright: "2026 Stoic Dreams",
            description: "Task Proxy",
            file_name: "Task Proxy.exe",
        }
    }

    fn read16(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }

    fn read32(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    /// Each resource in a `.res` file: type, id and data.
    fn resources(res: &[u8]) -> Vec<(u16, u16, Vec<u8>)> {
        let mut found = Vec::new();
        let mut at = 0;
        while at < res.len() {
            let (data, header) = (read32(res, at) as usize, read32(res, at + 4) as usize);
            assert_eq!(read16(res, at + 8), 0xFFFF);
            found.push((read16(res, at + 10), read16(res, at + 14), res[at + header..at + header + data].to_vec()));
            at += header + data;
            at = at.next_multiple_of(4);
        }
        found
    }

    /// The app's own icon goes in whole: every image as an icon, grouped under `ICON_ID` with each one's sizes, and
    /// the version information names the product, its file and its version.
    #[test]
    fn the_exe_gets_the_apps_icon_and_its_name() {
        let ico = include_bytes!("../icons/icon.ico");
        let res = res_file(ico, &info()).unwrap();
        let found = resources(&res);
        assert_eq!((found[0].0, found[0].2.len()), (0, 0), "a .res starts empty");
        let images = ico_images(ico).unwrap();
        let icons: Vec<_> = found.iter().filter(|r| r.0 == RT_ICON).collect();
        assert_eq!(icons.len(), images.len());
        for ((_, id, data), (index, (_, bytes))) in icons.iter().zip(images.iter().enumerate()) {
            assert_eq!((*id as usize, data.as_slice()), (index + 1, *bytes));
        }
        let group = &found.iter().find(|r| r.0 == RT_GROUP_ICON && r.1 == ICON_ID).unwrap().2;
        assert_eq!((read16(group, 2), read16(group, 4) as usize), (1, images.len()));
        assert_eq!(group.len(), 6 + 14 * images.len());
        assert_eq!(read16(group, 6 + 12), 1, "the first entry is icon 1");
        for entry in 0..images.len() {
            assert_eq!(read16(group, 6 + 14 * entry + 4), 1, "each image has one plane, as resource compilers write");
        }
        let version = &found.iter().find(|r| r.0 == RT_VERSION).unwrap().2;
        assert_eq!(read16(version, 0) as usize, version.len());
        let text: String = char::decode_utf16(version.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])))
            .map(|c| c.unwrap_or('?'))
            .collect();
        for expected in ["VS_VERSION_INFO", "ProductName\0\0Task Proxy", "OriginalFilename\0Task Proxy.exe", "FileVersion\0\u{0}2.3.4"] {
            assert!(text.contains(expected), "{expected:?} in {text:?}");
        }
        // (After the header and "VS_VERSION_INFO", to 4 bytes)
        let fixed = 40;
        assert_eq!(read32(version, fixed), 0xFEEF04BD);
        assert_eq!((read32(version, fixed + 8), read32(version, fixed + 12)), ((2 << 16) | 3, 4 << 16));
    }

    #[test]
    fn a_file_that_isnt_an_icon_is_refused() {
        assert!(res_file(b"\x89PNG\r\n", &info()).is_err());
        assert!(res_file(&[0, 0, 1, 0, 1, 0], &info()).is_err());
    }
}
