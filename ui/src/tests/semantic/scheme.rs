use super::*;

fn dark(kind: &str, modifiers: &[&str]) -> Option<Look> {
    Scheme::for_mode(ThemeMode::Dark)
        .rule_of(kind, modifiers)
        .map(|rule| rule.look)
}

fn rgb(red: u8, green: u8, blue: u8) -> Color {
    Color::Rgb(red, green, blue)
}

#[test]
fn the_kinds_of_the_scheme_have_its_colors() {
    assert_eq!(dark("method", &[]).unwrap().color, rgb(0x82, 0xAA, 0xFF));
    assert_eq!(dark("function", &[]).unwrap().color, rgb(0x82, 0xAA, 0xFF));
    assert_eq!(dark("keyword", &[]).unwrap().color, rgb(0xF8, 0x5F, 0xCD));
    assert_eq!(dark("struct", &[]).unwrap().color, rgb(0xFF, 0xCB, 0x6B));
    assert_eq!(dark("enum", &[]).unwrap().color, rgb(0x08, 0xB7, 0x20));
    assert_eq!(dark("variable", &[]).unwrap().color, rgb(0xE5, 0xFB, 0xCD));
    assert_eq!(dark("parameter", &[]).unwrap().color, rgb(0xA9, 0xDC, 0x76));
    assert_eq!(
        dark("constParameter", &[]).unwrap().color,
        rgb(0xFF, 0x9C, 0xAC)
    );
    assert_eq!(dark("static", &[]).unwrap().color, rgb(255, 255, 255));
}

#[test]
fn type_kinds_have_distinct_colors_and_unsafe_tokens_get_a_golden_rounded_background() {
    let scheme = Scheme::for_mode(ThemeMode::Dark);
    let colors: Vec<Color> = [
        "struct",
        "enum",
        "builtinType",
        "typeAlias",
        "typeParameter",
        "union",
        "interface",
    ]
    .iter()
    .map(|kind| {
        scheme
            .rule_of(kind, &[])
            .expect(kind)
            .look
            .color
    })
    .collect();
    for (i, color) in colors.iter().enumerate() {
        assert!(
            colors
                .iter()
                .skip(i + 1)
                .all(|other| other != color),
            "every type kind has its own color: {colors:?}"
        );
    }

    // Unsafe modifier applies a high-contrast golden rounded pill on meaningful tokens, but not on punctuation.
    let unsafe_fn = scheme
        .style_for("function", &["unsafe"])
        .unwrap();
    assert_eq!(unsafe_fn.color, Some(scheme.unsafe_foreground()));
    assert_eq!(unsafe_fn.background_color, Some(scheme.unsafe_background()));
    assert_eq!(unsafe_fn.background_radius, Some(Scheme::UNSAFE_RADIUS));

    let unsafe_kw = scheme
        .style_for("keyword", &["unsafe"])
        .unwrap();
    assert_eq!(unsafe_kw.color, Some(scheme.unsafe_foreground()));
    assert_eq!(unsafe_kw.font_weight, Some(FontWeight::Bold));
    assert_eq!(unsafe_kw.background_color, Some(scheme.unsafe_background()));

    let unsafe_op = scheme
        .style_for("operator", &["unsafe"])
        .unwrap();
    assert_eq!(unsafe_op.color, Some(scheme.unsafe_foreground()));
    assert_eq!(unsafe_op.background_color, Some(scheme.unsafe_background()));
    assert_eq!(unsafe_op.background_radius, Some(Scheme::UNSAFE_RADIUS));

    assert!(
        scheme
            .style_for("parenthesis", &["unsafe"])
            .is_none()
    );
    assert!(
        scheme
            .style_for("punctuation", &["unsafe"])
            .is_none()
    );
}

#[test]
fn a_trait_is_bold_and_a_constant_is_bold_and_the_mutable_are_underlined() {
    let interface = dark("interface", &[]).unwrap();
    assert_eq!(
        (interface.color, interface.bold, interface.underline),
        (rgb(0xFC, 0xA2, 0x48), true, false)
    );
    let constant = dark("variable", &["constant"]).unwrap();
    assert_eq!(
        (constant.color, constant.bold, constant.underline),
        (rgb(0xFF, 0x9C, 0xAC), true, false)
    );
    for (kind, mutable, bold) in [
        ("variable", rgb(0xFF, 0x6B, 0x81), false),
        ("parameter", rgb(0xFF, 0x6B, 0x81), false),
        // A mutable static is the white bold of a static, underlined as every mutable name is.
        ("static", rgb(255, 255, 255), true),
    ] {
        let look = dark(kind, &["mutable"]).unwrap();
        assert_eq!(
            (look.color, look.underline, look.bold),
            (mutable, true, bold),
            "{kind}"
        );
    }
    let plain = dark("variable", &[]).unwrap();
    assert!(!plain.underline && !plain.bold);
}

#[test]
fn the_rule_that_asks_for_the_most_modifiers_of_those_a_token_has_is_the_one() {
    // A variable that is mutable is not the plain variable of the scheme, and one that is static and mutable is a static one.
    assert_eq!(
        dark("variable", &["declaration", "mutable"])
            .unwrap()
            .color,
        rgb(0xFF, 0x6B, 0x81)
    );
    assert_eq!(
        dark("variable", &["static", "mutable"])
            .unwrap()
            .color,
        rgb(255, 255, 255)
    );
    assert!(
        dark("variable", &["static", "mutable"])
            .unwrap()
            .underline
    );
    assert_eq!(
        dark("variable", &["static"]).unwrap().color,
        rgb(255, 255, 255)
    );
    assert!(!dark("variable", &["static"]).unwrap().underline);
    assert_eq!(
        dark("variable", &["readonly", "declaration"])
            .unwrap()
            .color,
        rgb(0xA9, 0xDC, 0x76)
    );
    // A keyword of the flow of control is not the plain keyword.
    assert_eq!(
        dark("keyword", &["controlFlow"]).unwrap().color,
        rgb(0x9F, 0x1A, 0xD8)
    );
    assert_eq!(
        dark("keyword", &["controlFlow", "unsafe"])
            .unwrap()
            .color,
        rgb(0x9F, 0x1A, 0xD8),
        "a modifier no rule asks for is no matter"
    );
    assert_eq!(
        dark("keyword", &["unsafe"]).unwrap().color,
        rgb(0xF8, 0x5F, 0xCD)
    );
}

#[test]
fn what_no_rule_is_for_is_left_to_the_grammar() {
    for kind in ["string", "comment", "number", "operator", "unknownKind", ""] {
        assert!(dark(kind, &[]).is_none(), "{kind}");
        assert!(
            Scheme::for_mode(ThemeMode::Dark)
                .style_for(kind, &["mutable"])
                .is_none(),
            "{kind}"
        );
    }
    // A rule that asks for a modifier does not match a token that does not have it, and has no rule of its kind that asks for none.
    assert!(dark("const", &[]).is_some());
    assert!(
        dark("static", &["readonly"]).is_some(),
        "a static is a static whatever else it is"
    );
}

#[test]
fn the_style_of_a_token_is_its_color_and_its_weight_and_its_line() {
    let scheme = Scheme::for_mode(ThemeMode::Dark);
    let mutable = scheme
        .style_for("variable", &["mutable"])
        .unwrap();
    assert_eq!(mutable.color, Some(rgb(0xFF, 0x6B, 0x81)));
    assert_eq!(mutable.text_decoration, Some(TextDecoration::Underline));
    assert_eq!(mutable.font_weight, None);
    let bold = scheme.style_for("interface", &[]).unwrap();
    assert_eq!(bold.font_weight, Some(FontWeight::Bold));
    assert_eq!(bold.text_decoration, None);
}

#[test]
fn the_light_scheme_has_the_same_rules_in_colors_that_read_on_a_white_page() {
    let (dark_scheme, light_scheme) = (
        Scheme::for_mode(ThemeMode::Dark),
        Scheme::for_mode(ThemeMode::Light),
    );
    assert_eq!(dark_scheme.rules.len(), light_scheme.rules.len());
    for (dark_rule, light_rule) in dark_scheme.rules.iter().zip(light_scheme.rules) {
        assert_eq!(
            (dark_rule.kind, dark_rule.modifiers),
            (light_rule.kind, light_rule.modifiers)
        );
        assert_eq!(
            (dark_rule.look.bold, dark_rule.look.underline),
            (light_rule.look.bold, light_rule.look.underline)
        );
        let (red, green, blue, _) = light_rule.look.color.to_rgba();
        let luma = 0.299 * f32::from(red) + 0.587 * f32::from(green) + 0.114 * f32::from(blue);
        assert!(luma < 160.0, "{} on white: {luma}", light_rule.kind);
    }
}

/// The `std` and the `time` of `std::time::Duration`: rust-analyzer says `namespace` of a module and of a crate, and with no rule they
/// were left as plain as the text beside them.
#[test]
fn a_module_and_a_crate_have_a_color_of_their_own_in_both_modes() {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let scheme = Scheme::for_mode(mode);
        let rule = scheme
            .rule_of("namespace", &[])
            .unwrap_or_else(|| panic!("{mode:?}: a module has a rule"));
        assert!(
            !rule.look.bold && !rule.look.underline,
            "{mode:?}: it is a color and nothing else"
        );
        // A crate is a namespace with more to say about it, and is not told from a module.
        assert_eq!(
            scheme
                .rule_of("namespace", &["crateRoot", "library"])
                .map(|rule| rule.look.color),
            Some(rule.look.color),
            "{mode:?}"
        );
        assert!(
            scheme
                .rules
                .iter()
                .filter(|other| other.kind != "namespace")
                .all(|other| other.look.color != rule.look.color),
            "{mode:?}: no other kind of name has the color of a module"
        );
        assert!(scheme.style_for("namespace", &[]).is_some());
        // Far enough from every other color, and farther from the blue of a method, which a path leads to: a `time::` that looks like a
        // `from_millis(` is read as one.
        for other in scheme
            .rules
            .iter()
            .filter(|other| other.kind != "namespace")
        {
            let floor = if matches!(other.kind, "function" | "method") {
                100.0
            } else {
                45.0
            };
            let distance = distance(rule.look.color, other.look.color);
            assert!(
                distance >= floor,
                "{mode:?}: a module is {distance:.0} from {} and must be {floor} at least",
                other.kind
            );
        }
    }
}

/// How far apart two colors are, as the length of the line between them in red, green and blue.
fn distance(a: Color, b: Color) -> f32 {
    let (a, b) = (a.to_rgba(), b.to_rgba());
    let part = |a: u8, b: u8| (f32::from(a) - f32::from(b)).powi(2);
    (part(a.0, b.0) + part(a.1, b.1) + part(a.2, b.2)).sqrt()
}

/// A `static`, whether the server says it is a `static` or a variable that is static, and whether or not it is mutable: bold, and the
/// white of the dark page. On a white page it is the dark of the ink, which is what white is there: white itself would be gone.
#[test]
fn a_static_is_bold_and_white_on_the_dark_page_and_as_dark_as_the_ink_on_the_light_one() {
    for (mode, ink) in [
        (ThemeMode::Dark, rgb(255, 255, 255)),
        (ThemeMode::Light, rgb(24, 24, 32)),
    ] {
        let scheme = Scheme::for_mode(mode);
        for (kind, modifiers) in [
            ("static", &[][..]),
            ("static", &["mutable"][..]),
            ("static", &["declaration", "readonly"][..]),
            ("variable", &["static"][..]),
            ("variable", &["static", "mutable"][..]),
            ("variable", &["declaration", "static"][..]),
        ] {
            let look = scheme
                .rule_of(kind, modifiers)
                .unwrap_or_else(|| panic!("{mode:?} {kind} {modifiers:?}"))
                .look;
            assert_eq!(look.color, ink, "{mode:?} {kind} {modifiers:?}");
            assert!(look.bold, "{mode:?} {kind} {modifiers:?} is bold");
            assert_eq!(
                look.underline,
                modifiers.contains(&"mutable"),
                "{mode:?} {kind} {modifiers:?}: only a mutable one is underlined"
            );
        }
    }
    // It is read on the page it is on: the light one is far from white, and the dark one is far from black.
    let light = scheme_color(ThemeMode::Light).to_rgba();
    assert!(
        [light.0, light.1, light.2]
            .iter()
            .all(|channel| *channel < 80),
        "{light:?}"
    );
}

fn scheme_color(mode: ThemeMode) -> Color {
    Scheme::for_mode(mode)
        .rule_of("static", &[])
        .expect("a rule")
        .look
        .color
}
