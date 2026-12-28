use super::*;

#[test]
fn script_parser_skips_blanks_and_comments_and_keeps_order() {
    let text = "# setup\n\nload '/a b.so'\n   \n  # note\nlist plugins\n";
    let lines = parse_script(text);
    assert_eq!(
        lines,
        vec![
            ScriptLine {
                line: 3,
                command: "load '/a b.so'".into()
            },
            ScriptLine {
                line: 6,
                command: "list plugins".into()
            },
        ]
    );
}

#[test]
fn script_lines_are_trimmed() {
    let lines = parse_script("   volume 1 0.5   \n");
    assert_eq!(lines[0].command, "volume 1 0.5");
}

fn params_of(text: &str) -> Result<Vec<ParamDecl>, String> {
    parse_script_meta(text).map(|meta| meta.params)
}

fn params(pairs: &[(&str, &str)]) -> ParamValues {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn param_headers_read_required_and_optional() {
    let text = "# spaph: param alias\n# spaph: param device=\n# spaph: param midi=3\nplugin load x as $alias\n";
    let decls = params_of(text).unwrap();
    assert_eq!(
        decls,
        vec![
            ParamDecl {
                name: "alias".into(),
                default: None
            },
            ParamDecl {
                name: "device".into(),
                default: Some(String::new())
            },
            ParamDecl {
                name: "midi".into(),
                default: Some("3".into())
            },
        ]
    );
}

#[test]
fn param_header_ignores_spaces_around_equals() {
    let decls =
        params_of("# spaph: param plugin_name= amsynth\n# spaph: param midi =  2\n").unwrap();
    assert_eq!(
        decls,
        vec![
            ParamDecl {
                name: "plugin_name".into(),
                default: Some("amsynth".into())
            },
            ParamDecl {
                name: "midi".into(),
                default: Some("2".into())
            },
        ]
    );
}

#[test]
fn param_header_needs_a_name() {
    assert!(
        params_of("# spaph: param\n")
            .unwrap_err()
            .contains("needs a name")
    );
    assert!(
        params_of("# spaph: param 1x\n")
            .unwrap_err()
            .contains("invalid parameter name")
    );
    assert!(
        params_of("# spaph: param a b\n")
            .unwrap_err()
            .contains("invalid parameter name")
    );
}

#[test]
fn param_header_declared_twice_is_rejected() {
    let err = params_of("# spaph: param a\n# spaph: param a=\n").unwrap_err();
    assert!(err.contains("declared twice"), "{err}");
}

#[test]
fn plain_comments_are_not_metadata() {
    assert_eq!(
        params_of("# parameters are cool\n# note\n").unwrap(),
        vec![]
    );
}

#[test]
fn param_args_split_on_first_equals() {
    let tokens = vec![
        "alias=strum2".to_string(),
        "device=Scarlett Solo".to_string(),
        "x=a=b".to_string(),
    ];
    assert_eq!(
        parse_param_args(&tokens).unwrap(),
        params(&[
            ("alias", "strum2"),
            ("device", "Scarlett Solo"),
            ("x", "a=b")
        ])
    );
}

#[test]
fn param_args_must_be_named() {
    let err = parse_param_args(&["strum2".to_string()]).unwrap_err();
    assert!(err.contains("expected name=value"), "{err}");
    let err = parse_param_args(&["1x=2".to_string()]).unwrap_err();
    assert!(err.contains("invalid parameter name"), "{err}");
}

#[test]
fn param_args_given_twice_is_rejected() {
    let tokens = vec!["a=1".to_string(), "a=2".to_string()];
    assert!(
        parse_param_args(&tokens)
            .unwrap_err()
            .contains("given twice")
    );
}

#[test]
fn bind_requires_required_params() {
    let decls = params_of("# spaph: param alias\n").unwrap();
    let err = bind_params(&decls, &ParamValues::new()).unwrap_err();
    assert!(err.contains("missing required parameter 'alias'"), "{err}");
}

#[test]
fn bind_fills_defaults() {
    let decls = params_of("# spaph: param a\n# spaph: param b=\n# spaph: param c=7\n").unwrap();
    let bound = bind_params(&decls, &params(&[("a", "1")])).unwrap();
    assert_eq!(bound, params(&[("a", "1"), ("b", ""), ("c", "7")]));
}

#[test]
fn bind_rejects_undeclared_param() {
    let decls = params_of("# spaph: param a\n").unwrap();
    let err = bind_params(&decls, &params(&[("a", "1"), ("typo", "2")])).unwrap_err();
    assert!(err.contains("unknown parameter 'typo'"), "{err}");
}

#[test]
fn bind_rejects_params_for_script_without_headers() {
    let err = bind_params(&[], &params(&[("a", "1")])).unwrap_err();
    assert!(err.contains("takes no parameters"), "{err}");
}

#[test]
fn substitute_replaces_names() {
    let values = params(&[("alias", "strum2"), ("midi", "2")]);
    assert_eq!(
        substitute_params("midi connect midi1 $alias $midi", &values).unwrap(),
        "midi connect midi1 strum2 2"
    );
}

#[test]
fn substitute_empty_value_disappears() {
    let values = params(&[("midi", "")]);
    assert_eq!(
        substitute_params("midi connect midi1 strum $midi", &values).unwrap(),
        "midi connect midi1 strum "
    );
    let tokens =
        split_args_for_test(&substitute_params("midi connect midi1 strum $midi", &values).unwrap());
    assert_eq!(tokens, vec!["midi", "connect", "midi1", "strum"]);
}

#[test]
fn substitute_quotes_values_with_spaces() {
    let values = params(&[("device", "Scarlett Solo USB")]);
    let line = substitute_params("audio connect strum $device", &values).unwrap();
    assert_eq!(line, "audio connect strum 'Scarlett Solo USB'");
}

#[test]
fn substitute_uses_double_quotes_when_value_has_single_quote() {
    let values = params(&[("name", "it's a synth")]);
    let line = substitute_params("plugin load x as $name", &values).unwrap();
    assert_eq!(line, "plugin load x as \"it's a synth\"");
}

#[test]
fn substitute_rejects_value_with_both_quote_kinds() {
    let values = params(&[("name", "it's \"x\"")]);
    assert!(substitute_params("plugin load x as $name", &values).is_err());
}

#[test]
fn substitute_rejects_undeclared_name() {
    let err = substitute_params("midi connect midi1 $nope", &ParamValues::new()).unwrap_err();
    assert!(err.contains("unknown parameter '$nope'"), "{err}");
}

#[test]
fn substitute_leaves_lone_dollar_alone() {
    assert_eq!(
        substitute_params("cost $ 5 $1", &ParamValues::new()).unwrap(),
        "cost $ 5 $1"
    );
}

#[test]
fn bind_script_without_headers_is_unchanged() {
    let lines = bind_script("master $x\n", &ParamValues::new()).unwrap();
    assert_eq!(
        lines,
        vec![ScriptLine {
            line: 1,
            command: "master $x".into()
        }]
    );
}

#[test]
fn bind_script_substitutes_each_line() {
    let text = "# spaph: param level\n\nmaster $level\n";
    let lines = bind_script(text, &params(&[("level", "0.5")])).unwrap();
    assert_eq!(
        lines,
        vec![ScriptLine {
            line: 3,
            command: "master 0.5".into()
        }]
    );
}

#[test]
fn bind_script_reports_undeclared_reference_with_line() {
    let text = "# spaph: param a\nmaster $a\nmaster $b\n";
    let err = bind_script(text, &params(&[("a", "1")])).unwrap_err();
    assert!(err.starts_with("line 3:"), "{err}");
    assert!(err.contains("unknown parameter '$b'"), "{err}");
}

/// Whitespace split, enough for lines without quotes.
fn split_args_for_test(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}
