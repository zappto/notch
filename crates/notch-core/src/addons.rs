//! Add-on files: the data and sounds a feature downloads when switched on.
//! The app verifies every file by size and SHA-256 before using it.

use std::io::Read;

use sha2::{Digest, Sha256};

pub struct AddonFile {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub url: Option<&'static str>,
}

pub struct Addon {
    pub id: &'static str,
    pub title: &'static str,
    pub blurb: &'static str,
    pub tag: &'static str,
    pub files: &'static [AddonFile],
    pub pro: bool,
}

pub const PRAYER_TIMES: Addon = Addon {
    id: "sholat",
    title: "Prayer times",
    blurb: "Today's times for your city and a reminder in the island.",
    tag: "addon-sholat-3",
    files: &[
        AddonFile {
            name: "places.json",
            size: 79_687,
            sha256: "4d2e1cd6c277b97273f415cf0460579db143fe92ac88f6e4bddb79cdf8cbf69b",
            url: None,
        },
        AddonFile {
            name: "adzan.m4a",
            size: 878_695,
            sha256: "6b8097fa7dfa43bd61ce65894396518ea65dd9d940e56b251ffc4ae5e78c7420",
            url: None,
        },
        AddonFile {
            name: "NOTICE.txt",
            size: 971,
            sha256: "166776256a3a8cb67e1ea42cd9b0f5ae17ddeca5bf7f35b72a0cd001a942ac2c",
            url: None,
        },
    ],
    pro: false,
};

impl AddonFile {
    pub fn url(&self, addon: &Addon) -> String {
        match self.url {
            Some(url) => url.to_string(),
            None => format!(
                "https://github.com/lucacadalora/oyenza-studio/releases/download/{}/{}",
                addon.tag, self.name
            ),
        }
    }

    pub fn matches(&self, bytes: &[u8]) -> bool {
        bytes.len() as u64 == self.size && sha256_hex(bytes) == self.sha256
    }

    pub fn matches_read(&self, mut reader: impl Read) -> bool {
        let mut hash = Sha256::new();
        let mut count = 0u64;
        let mut buf = [0u8; 64 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    count += n as u64;
                    if count > self.size {
                        return false;
                    }
                    hash.update(&buf[..n]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
        count == self.size && hex(hash.finalize().as_slice()) == self.sha256
    }
}

impl Addon {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }

    pub fn find(id: &str) -> Option<&'static Addon> {
        ALL.iter().copied().find(|addon| addon.id == id)
    }

    pub fn find_file(&self, name: &str) -> Option<&'static AddonFile> {
        self.files.iter().find(|file| file.name == name)
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(Sha256::digest(bytes).as_slice())
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub const ALL: [&Addon; 1] = [&PRAYER_TIMES];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_a_known_digest() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn the_prayer_place_list_matches_its_pinned_file() {
        let bytes = include_bytes!("../tests/fixtures/prayer/places.json");
        let file = PRAYER_TIMES.find_file("places.json").unwrap();
        assert!(file.matches(bytes));
        assert!(file.matches_read(&bytes[..]));
        assert!(!file.matches(&bytes[1..]));
        let list = crate::prayer::PlaceList::parse(std::str::from_utf8(bytes).unwrap()).unwrap();
        assert_eq!(list.places.len(), 520);
        let notice = include_bytes!("../tests/fixtures/prayer/NOTICE.txt");
        assert!(PRAYER_TIMES
            .find_file("NOTICE.txt")
            .unwrap()
            .matches(notice));
    }

    #[test]
    fn prayer_metadata_has_the_expected_size_and_url() {
        assert_eq!(PRAYER_TIMES.id, "sholat");
        assert_eq!(PRAYER_TIMES.size(), 959_353);
        assert_eq!(
            PRAYER_TIMES.files[1].url(&PRAYER_TIMES),
            "https://github.com/lucacadalora/oyenza-studio/releases/download/addon-sholat-3/adzan.m4a"
        );
        assert!(Addon::find("sholat").is_some());
        assert!(Addon::find("other").is_none());
    }
}
