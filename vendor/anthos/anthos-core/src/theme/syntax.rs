use gpui::Hsla;

use super::{hex, Appearance, BaseColor};

/// Semantic code-highlighting palette matched to each complete theme.
#[derive(Clone, Copy, Debug)]
pub struct SyntaxTheme {
    pub keyword: Hsla,
    pub type_name: Hsla,
    pub function: Hsla,
    pub macro_call: Hsla,
    pub string: Hsla,
    pub number: Hsla,
    pub comment: Hsla,
    pub doc_comment: Hsla,
    pub attribute: Hsla,
    pub lifetime: Hsla,
    pub operator: Hsla,
    pub property: Hsla,
}

impl SyntaxTheme {
    pub fn light() -> Self {
        Self::from_codes([
            0xcf222e, 0x953800, 0x8250df, 0x0550ae, 0x0a3069, 0x0550ae, 0x6e7781, 0x57606a,
            0x116329, 0x953800, 0x57606a, 0x0550ae,
        ])
    }

    pub fn dark() -> Self {
        Self::from_codes([
            0xff7b72, 0xffa657, 0xd2a8ff, 0x79c0ff, 0xa5d6ff, 0x79c0ff, 0x8b949e, 0x9ea7b3,
            0x7ee787, 0xffa657, 0x8b949e, 0x79c0ff,
        ])
    }

    fn from_codes(c: [u32; 12]) -> Self {
        Self {
            keyword: hex(c[0]),
            type_name: hex(c[1]),
            function: hex(c[2]),
            macro_call: hex(c[3]),
            string: hex(c[4]),
            number: hex(c[5]),
            comment: hex(c[6]),
            doc_comment: hex(c[7]),
            attribute: hex(c[8]),
            lifetime: hex(c[9]),
            operator: hex(c[10]),
            property: hex(c[11]),
        }
    }

    pub fn for_palette(base: BaseColor, appearance: Appearance) -> Self {
        let c = match (base, appearance) {
            (BaseColor::Catppuccin, Appearance::Light) => [
                0x8839ef, 0xdf8e1d, 0x1e66f5, 0x179299, 0x40a02b, 0xfe640b, 0x8c8fa1, 0x7c7f93,
                0xea76cb, 0xd20f39, 0x04a5e5, 0x7287fd,
            ],
            (BaseColor::Catppuccin, Appearance::Dark) => [
                0xcba6f7, 0xf9e2af, 0x89b4fa, 0x94e2d5, 0xa6e3a1, 0xfab387, 0x6c7086, 0x7f849c,
                0xf5c2e7, 0xf38ba8, 0x89dceb, 0xb4befe,
            ],
            (BaseColor::Solarized, Appearance::Light) => [
                0x859900, 0xb58900, 0x268bd2, 0xcb4b16, 0x2aa198, 0xd33682, 0x93a1a1, 0x839496,
                0x6c71c4, 0xdc322f, 0x657b83, 0x268bd2,
            ],
            (BaseColor::Solarized, Appearance::Dark) => [
                0x859900, 0xb58900, 0x268bd2, 0xcb4b16, 0x2aa198, 0xd33682, 0x586e75, 0x657b83,
                0x6c71c4, 0xdc322f, 0x839496, 0x268bd2,
            ],
            (BaseColor::TokyoNight, Appearance::Light) => [
                0x9854f1, 0x007197, 0x2e7de9, 0x118c74, 0x587539, 0xb15c00, 0x848cb5, 0x68709a,
                0x9854f1, 0xf52a65, 0x006a83, 0x387068,
            ],
            (BaseColor::TokyoNight, Appearance::Dark) => [
                0xbb9af7, 0x2ac3de, 0x7aa2f7, 0x7dcfff, 0x9ece6a, 0xff9e64, 0x565f89, 0x737aa2,
                0xbb9af7, 0xf7768e, 0x89ddff, 0x73daca,
            ],
            (BaseColor::Nord, Appearance::Light) => [
                0x5e81ac, 0x00738a, 0x4c719c, 0x5e81ac, 0x4f7a3e, 0x9a5980, 0x8892a4, 0x6d788d,
                0xd08770, 0xbf616a, 0x5e81ac, 0x3b6998,
            ],
            (BaseColor::Nord, Appearance::Dark) => [
                0x81a1c1, 0x8fbcbb, 0x88c0d0, 0x5e81ac, 0xa3be8c, 0xb48ead, 0x616e88, 0x7b88a1,
                0xd08770, 0xbf616a, 0x81a1c1, 0x88c0d0,
            ],
            (BaseColor::Gruvbox, Appearance::Light) => [
                0x9d0006, 0xb57614, 0x79740e, 0x076678, 0x79740e, 0x8f3f71, 0x928374, 0x7c6f64,
                0xaf3a03, 0x9d0006, 0x504945, 0x076678,
            ],
            (BaseColor::Gruvbox, Appearance::Dark) => [
                0xfb4934, 0xfabd2f, 0xb8bb26, 0x8ec07c, 0xb8bb26, 0xd3869b, 0x928374, 0xa89984,
                0xfe8019, 0xfb4934, 0xd5c4a1, 0x83a598,
            ],
            (BaseColor::RosePine, Appearance::Light) => [
                0x286983, 0x56949f, 0xd7827e, 0x907aa9, 0xea9d34, 0xb4637a, 0x9893a5, 0x797593,
                0x907aa9, 0xb4637a, 0x797593, 0x56949f,
            ],
            (BaseColor::RosePine, Appearance::Dark) => [
                0x31748f, 0x9ccfd8, 0xebbcba, 0xc4a7e7, 0xf6c177, 0xeb6f92, 0x6e6a86, 0x908caa,
                0xc4a7e7, 0xeb6f92, 0x908caa, 0x9ccfd8,
            ],
            (BaseColor::Dracula, Appearance::Light) => [
                0xa3144d, 0x036a96, 0x14710a, 0x644ac9, 0x846e15, 0x644ac9, 0x6c664b, 0x55503b,
                0xa34d14, 0xa3144d, 0xa3144d, 0x036a96,
            ],
            (BaseColor::Dracula, Appearance::Dark) => [
                0xff79c6, 0x8be9fd, 0x50fa7b, 0xbd93f9, 0xf1fa8c, 0xbd93f9, 0x6272a4, 0x798bc0,
                0xffb86c, 0xff5555, 0xff79c6, 0x8be9fd,
            ],
            (_, Appearance::Light) => return Self::light(),
            (_, Appearance::Dark) => return Self::dark(),
        };
        Self::from_codes(c)
    }
}
