use gpui::Hsla;

use super::hex;

/// Light or dark rendering of a theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Appearance {
    Light,
    Dark,
}

/// How the application chooses its [`Appearance`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
pub enum ThemeMode {
    Light,
    #[default]
    Dark,
    /// Follow the operating system's light/dark setting.
    System,
}

/// Complete theme palettes (5 `shadcn/ui` neutral classics + 7 full-stack curated palettes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
pub enum BaseColor {
    // --- Shadcn Classics ---
    #[default]
    Zinc,
    Slate,
    Stone,
    Neutral,
    Gray,
    // --- Complete Curated Palettes ---
    Catppuccin,
    Solarized,
    TokyoNight,
    Nord,
    Gruvbox,
    RosePine,
    Dracula,
}

impl BaseColor {
    pub const SHADCN: [BaseColor; 5] = [
        BaseColor::Zinc,
        BaseColor::Slate,
        BaseColor::Stone,
        BaseColor::Neutral,
        BaseColor::Gray,
    ];

    pub const CURATED: [BaseColor; 7] = [
        BaseColor::Catppuccin,
        BaseColor::Solarized,
        BaseColor::TokyoNight,
        BaseColor::Nord,
        BaseColor::Gruvbox,
        BaseColor::RosePine,
        BaseColor::Dracula,
    ];

    pub const ALL: [BaseColor; 12] = [
        BaseColor::Zinc,
        BaseColor::Slate,
        BaseColor::Stone,
        BaseColor::Neutral,
        BaseColor::Gray,
        BaseColor::Catppuccin,
        BaseColor::Solarized,
        BaseColor::TokyoNight,
        BaseColor::Nord,
        BaseColor::Gruvbox,
        BaseColor::RosePine,
        BaseColor::Dracula,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BaseColor::Zinc => "Zinc",
            BaseColor::Slate => "Slate",
            BaseColor::Stone => "Stone",
            BaseColor::Neutral => "Neutral",
            BaseColor::Gray => "Gray",
            BaseColor::Catppuccin => "Catppuccin",
            BaseColor::Solarized => "Solarized",
            BaseColor::TokyoNight => "Tokyo Night",
            BaseColor::Nord => "Nord",
            BaseColor::Gruvbox => "Gruvbox",
            BaseColor::RosePine => "Rosé Pine",
            BaseColor::Dracula => "Dracula",
        }
    }

    pub fn variant_name(self, appearance: Appearance) -> &'static str {
        match (self, appearance) {
            (BaseColor::Zinc, Appearance::Light) => "Zinc Light",
            (BaseColor::Zinc, Appearance::Dark) => "Zinc Dark",
            (BaseColor::Slate, Appearance::Light) => "Slate Light",
            (BaseColor::Slate, Appearance::Dark) => "Slate Dark",
            (BaseColor::Stone, Appearance::Light) => "Stone Light",
            (BaseColor::Stone, Appearance::Dark) => "Stone Dark",
            (BaseColor::Neutral, Appearance::Light) => "Neutral Light",
            (BaseColor::Neutral, Appearance::Dark) => "Neutral Dark",
            (BaseColor::Gray, Appearance::Light) => "Gray Light",
            (BaseColor::Gray, Appearance::Dark) => "Gray Dark",
            (BaseColor::Catppuccin, Appearance::Light) => "Catppuccin Latte",
            (BaseColor::Catppuccin, Appearance::Dark) => "Catppuccin Mocha",
            (BaseColor::Solarized, Appearance::Light) => "Solarized Light",
            (BaseColor::Solarized, Appearance::Dark) => "Solarized Dark",
            (BaseColor::TokyoNight, Appearance::Light) => "Tokyo Night Day",
            (BaseColor::TokyoNight, Appearance::Dark) => "Tokyo Night",
            (BaseColor::Nord, Appearance::Light) => "Nord Snow Storm",
            (BaseColor::Nord, Appearance::Dark) => "Nord Polar Night",
            (BaseColor::Gruvbox, Appearance::Light) => "Gruvbox Light",
            (BaseColor::Gruvbox, Appearance::Dark) => "Gruvbox Dark",
            (BaseColor::RosePine, Appearance::Light) => "Rosé Pine Dawn",
            (BaseColor::RosePine, Appearance::Dark) => "Rosé Pine",
            (BaseColor::Dracula, Appearance::Light) => "Alucard Light",
            (BaseColor::Dracula, Appearance::Dark) => "Dracula",
        }
    }

    pub fn is_curated(self) -> bool {
        !matches!(
            self,
            BaseColor::Zinc
                | BaseColor::Slate
                | BaseColor::Stone
                | BaseColor::Neutral
                | BaseColor::Gray
        )
    }

    pub fn family_label(self) -> &'static str {
        if self.is_curated() {
            "Curated Palette"
        } else {
            "Shadcn Classic"
        }
    }

    /// Tailwind v4 11-step surface shades (50..950) for the 5 `shadcn/ui` neutral bases.
    pub(super) fn shadcn_ramp(self) -> [u32; 11] {
        match self {
            BaseColor::Slate => [
                0xf8fafc, 0xf1f5f9, 0xe2e8f0, 0xcad5e2, 0x90a1b9, 0x62748e, 0x45556c, 0x314158,
                0x1d293d, 0x0f172b, 0x020618,
            ],
            BaseColor::Stone => [
                0xfafaf9, 0xf5f5f4, 0xe7e5e4, 0xd6d3d1, 0xa6a09b, 0x79716b, 0x57534d, 0x44403b,
                0x292524, 0x1c1917, 0x0c0a09,
            ],
            BaseColor::Neutral => [
                0xfafafa, 0xf5f5f5, 0xe5e5e5, 0xd4d4d4, 0xa1a1a1, 0x737373, 0x525252, 0x404040,
                0x262626, 0x171717, 0x0a0a0a,
            ],
            BaseColor::Gray => [
                0xf9fafb, 0xf3f4f6, 0xe5e7eb, 0xd1d5dc, 0x99a1af, 0x6a7282, 0x4a5565, 0x364153,
                0x1e2939, 0x101828, 0x030712,
            ],
            _ => [
                0xfafafa, 0xf4f4f5, 0xe4e4e7, 0xd4d4d8, 0x9f9fa9, 0x71717b, 0x52525c, 0x3f3f46,
                0x27272a, 0x18181b, 0x09090b,
            ],
        }
    }

    /// Cohesive 5-stop `chart-1..chart-5` tonal ramp matched to the active palette.
    pub(super) fn chart_palette(self, appearance: Appearance) -> [Hsla; 5] {
        let codes: [u32; 5] = match (self, appearance) {
            (BaseColor::Zinc, Appearance::Light) => [0x2563eb, 0x0ea5e9, 0x6366f1, 0x38bdf8, 0x1e40af],
            (BaseColor::Zinc, Appearance::Dark) => [0x3b82f6, 0x38bdf8, 0x818cf8, 0x60a5fa, 0x1d4ed8],

            (BaseColor::Slate, Appearance::Light) => [0x0284c7, 0x0d9488, 0x475569, 0x38bdf8, 0x1e3a8a],
            (BaseColor::Slate, Appearance::Dark) => [0x38bdf8, 0x2dd4bf, 0x94a3b8, 0x0ea5e9, 0x6366f1],

            (BaseColor::Stone, Appearance::Light) => [0xd97706, 0xea580c, 0x78716c, 0xf59e0b, 0x9a3412],
            (BaseColor::Stone, Appearance::Dark) => [0xfbbf24, 0xf97316, 0xa8a29e, 0xf59e0b, 0xd97706],

            (BaseColor::Neutral, Appearance::Light) => [0x171717, 0x525252, 0x737373, 0xa3a3a3, 0x363636],
            (BaseColor::Neutral, Appearance::Dark) => [0xf5f5f5, 0xa3a3a3, 0x737373, 0xd4d4d4, 0x525252],

            (BaseColor::Gray, Appearance::Light) => [0x4f46e5, 0x7c3aed, 0x4b5563, 0x818cf8, 0x312e81],
            (BaseColor::Gray, Appearance::Dark) => [0x818cf8, 0xa78bfa, 0x9ca3af, 0x6366f1, 0xc4b5fd],

            (BaseColor::Catppuccin, Appearance::Light) => [0x8839ef, 0x1e66f5, 0x179299, 0xfe640b, 0xea76cb],
            (BaseColor::Catppuccin, Appearance::Dark) => [0xcba6f7, 0x89b4fa, 0x94e2d5, 0xfab387, 0xf5c2e7],

            (BaseColor::Solarized, Appearance::Light) => [0x268bd2, 0x2aa198, 0xb58900, 0xcb4b16, 0x6c71c4],
            (BaseColor::Solarized, Appearance::Dark) => [0x2aa198, 0x268bd2, 0xb58900, 0x859900, 0xd33682],

            (BaseColor::TokyoNight, Appearance::Light) => [0x2e7de9, 0x9854f1, 0x007197, 0xb15c00, 0xf52a65],
            (BaseColor::TokyoNight, Appearance::Dark) => [0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xe0af68, 0x9ece6a],

            (BaseColor::Nord, Appearance::Light) => [0x5e81ac, 0x81a1c1, 0x88c0d0, 0xa3be8c, 0xb48ead],
            (BaseColor::Nord, Appearance::Dark) => [0x88c0d0, 0x81a1c1, 0x8fbcbb, 0xa3be8c, 0xebcb8b],

            (BaseColor::Gruvbox, Appearance::Light) => [0xd65d0e, 0xb57614, 0x79740e, 0x076678, 0x8f3f71],
            (BaseColor::Gruvbox, Appearance::Dark) => [0xfe8019, 0xfabd2f, 0xb8bb26, 0x83a598, 0xd3869b],

            (BaseColor::RosePine, Appearance::Light) => [0x907aa9, 0xd7827e, 0x286983, 0xea9d34, 0x56949f],
            (BaseColor::RosePine, Appearance::Dark) => [0xc4a7e7, 0xebbcba, 0x9ccfd8, 0xf6c177, 0x31748f],

            (BaseColor::Dracula, Appearance::Light) => [0x644ac9, 0xa3144d, 0x036a96, 0x14710a, 0x846e15],
            (BaseColor::Dracula, Appearance::Dark) => [0xbd93f9, 0xff79c6, 0x8be9fd, 0x50fa7b, 0xffb86c],
        };
        codes.map(hex)
    }
}
