use super::*;

#[test]
fn all_palettes_have_distinct_light_and_dark_contrast() {
    for base in BaseColor::ALL {
        let light = Theme::new(base, Appearance::Light);
        let dark = Theme::new(base, Appearance::Dark);

        assert!(!light.is_dark);
        assert!(dark.is_dark);
        assert!(light.background.l > 0.85, "{base:?} light bg too dark");
        assert!(dark.background.l < 0.25, "{base:?} dark bg too bright");
        assert!(
            light.background.l - light.foreground.l > 0.45,
            "{base:?} light foreground/background contrast insufficient"
        );
        assert!(
            dark.foreground.l - dark.background.l > 0.45,
            "{base:?} dark foreground/background contrast insufficient"
        );

        assert_ne!(light.switch_thumb(false), light.switch_unchecked_track());
        assert_ne!(dark.switch_thumb(false), dark.switch_unchecked_track());
        assert_ne!(dark.switch_thumb(true), dark.primary);

        assert!(light.radius_xs() < light.radius_sm());
        assert!(light.radius_sm() < light.radius_md());
        assert!(light.radius_md() < light.radius_lg());
        assert!(light.radius_lg() < light.radius_xl());

        assert_ne!(dark.chart[0], dark.chart[1]);
        assert_ne!(light.chart[0], light.chart[1]);
    }
}

#[test]
fn sharp_radius_preset_squares_all_radius_tokens() {
    let sharp = Theme::new(BaseColor::Zinc, Appearance::Dark).with_radius(px(0.0));
    assert_eq!(sharp.radius_xs(), px(0.0));
    assert_eq!(sharp.radius_sm(), px(0.0));
    assert_eq!(sharp.radius_md(), px(0.0));
    assert_eq!(sharp.radius_lg(), px(0.0));
    assert_eq!(sharp.radius_xl(), px(0.0));
    assert_eq!(sharp.radius_full(), px(0.0));
    assert_eq!(sharp.radius_half(px(20.0)), px(0.0));

    let rounded = Theme::new(BaseColor::Zinc, Appearance::Dark).with_radius(px(10.0));
    assert_eq!(rounded.radius_full(), px(9999.0));
    assert_eq!(rounded.radius_half(px(20.0)), px(10.0));
}

#[test]
fn curated_palettes_have_unique_full_stack_surfaces_and_syntax() {
    for appearance in [Appearance::Light, Appearance::Dark] {
        for (i, &a) in BaseColor::CURATED.iter().enumerate() {
            let ta = Theme::new(a, appearance);
            for &b in &BaseColor::CURATED[i + 1..] {
                let tb = Theme::new(b, appearance);
                assert_ne!(
                    ta.background, tb.background,
                    "Curated palettes {a:?} and {b:?} ({appearance:?}) must have distinct backgrounds"
                );
                assert_ne!(
                    ta.sidebar, tb.sidebar,
                    "Curated palettes {a:?} and {b:?} ({appearance:?}) must have distinct sidebars"
                );
                assert_ne!(
                    ta.syntax.keyword, tb.syntax.keyword,
                    "Curated palettes {a:?} and {b:?} ({appearance:?}) must have distinct syntax tokens"
                );
            }
        }
    }
}

#[test]
fn chart_palettes_retheme_with_selected_base_color() {
    for appearance in [Appearance::Light, Appearance::Dark] {
        for (i, &a) in BaseColor::ALL.iter().enumerate() {
            let ta = Theme::new(a, appearance);
            for &b in &BaseColor::ALL[i + 1..] {
                let tb = Theme::new(b, appearance);
                assert_ne!(
                    ta.chart, tb.chart,
                    "Expected {:?} and {:?} ({:?}) to produce distinct chart ramps",
                    a, b, appearance
                );
            }
        }
    }
}
