use super::*;

fn edit(old_text: &str) -> crate::tools::TextEdit {
    crate::tools::TextEdit { old_text: old_text.into(), new_text: "changed".into(), ..Default::default() }
}

fn error(source: &str, old_text: &str) -> String {
    text_edits(source, &[edit(old_text)]).unwrap_err().to_string()
}

#[test]
fn rename_retry_recovers_from_transient_errors() {
    use std::{io::ErrorKind, time::Duration};

    let mut attempts = 0;
    let mut delays = Vec::new();
    retry_rename(
        || {
            attempts += 1;
            if attempts <= 2 {
                return Err(ErrorKind::PermissionDenied.into());
            }
            Ok(())
        },
        |error| error.kind() == ErrorKind::PermissionDenied,
        |delay| delays.push(delay),
    )
    .unwrap();
    assert_eq!(attempts, 3);
    assert_eq!(delays, [20, 40].map(Duration::from_millis));
}

#[test]
fn rename_retry_returns_non_transient_errors_immediately() {
    use std::io::ErrorKind;

    for kind in [ErrorKind::NotFound, ErrorKind::AlreadyExists, ErrorKind::IsADirectory] {
        let mut attempts = 0;
        let error = retry_rename(
            || {
                attempts += 1;
                Err(kind.into())
            },
            |error| error.kind() == ErrorKind::PermissionDenied,
            |_| panic!("non-transient error should not sleep"),
        )
        .unwrap_err();
        assert_eq!(attempts, 1);
        assert_eq!(error.kind(), kind);
    }
}

#[test]
fn rename_retry_caps_backoff_and_returns_the_last_error() {
    use std::{io::{Error, ErrorKind}, time::Duration};

    let mut attempts = 0;
    let mut delays = Vec::new();
    let error = retry_rename(
        || {
            attempts += 1;
            Err(Error::new(ErrorKind::PermissionDenied, attempts.to_string()))
        },
        |error| error.kind() == ErrorKind::PermissionDenied,
        |delay| delays.push(delay),
    )
    .unwrap_err();
    assert_eq!(attempts, 8);
    assert_eq!(error.to_string(), "8");
    assert_eq!(delays, [20, 40, 80, 160, 200, 200, 200].map(Duration::from_millis));
}

#[cfg(windows)]
#[test]
fn windows_rename_retry_classifies_sharing_errors_but_not_conflicts() {
    use std::io::{Error, ErrorKind};

    for code in [5, 32, 33] {
        assert!(is_transient_rename_error(&Error::from_raw_os_error(code)));
    }
    assert!(is_transient_rename_error(&ErrorKind::PermissionDenied.into()));
    assert!(!is_transient_rename_error(&ErrorKind::NotFound.into()));
    assert!(!is_transient_rename_error(&ErrorKind::AlreadyExists.into()));
}

#[cfg(windows)]
#[test]
fn windows_publish_new_does_not_replace_a_verbatim_destination() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let staged = root.join("staged.txt");
    let dest = root.join("destination.txt");
    fs::write(&staged, b"staged").unwrap();
    fs::write(&dest, b"existing").unwrap();

    assert_eq!(publish_new(&staged, &dest).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&dest).unwrap(), b"existing");
    rename_with_retry(&staged, &dest).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), b"staged");
    assert!(!staged.exists());
}

#[test]
fn unicode_fallback_replaces_source_byte_span_and_preserves_replacement_typography() {
    let prefix = "前缀";
    let source = "前缀“hello”\r\n中文 a — b\u{00a0}“尾声\r\n";
    let mut change = edit("\"hello\"\n中文 a - b \"");
    change.new_text = "“新”\u{202f}—\n下一行".into();
    let inserted = "“新”\u{202f}—\r\n下一行";
    let (updated, ranges) = text_edits_with_ranges(source, &[change]).unwrap();
    assert_eq!(updated, format!("{prefix}{inserted}尾声\r\n"));
    assert_eq!(ranges, vec![(prefix.len(), prefix.len() + inserted.len())]);

    // Normalize both sides, including a lone CR, without consuming neighboring text.
    assert_eq!(
        text_edits("始\"中\"\r尾末", &[edit("“中”\n尾")]).unwrap(),
        "始changed末"
    );
}

#[test]
fn unicode_fallback_uses_line_hint_or_replaces_all() {
    let source = "甲 ‘hello’ — x\r\n中间\r\n乙 ‚hello‛ − x\r\n";
    let mut change = edit("'hello' - x");
    for hint in [None, Some(2)] {
        change.line_hint = hint;
        let message = text_edits(source, std::slice::from_ref(&change)).unwrap_err().to_string();
        assert!(message.contains("ambiguous") && message.contains("lines 1, 3"), "{message}");
    }
    change.line_hint = Some(3);
    assert_eq!(text_edits(source, std::slice::from_ref(&change)).unwrap(),
               "甲 ‘hello’ — x\r\n中间\r\n乙 changed\r\n");
    change.line_hint = None;
    let expected = "甲 changed\r\n中间\r\n乙 changed\r\n";
    let (updated, ranges) =
        text_edits_with_ranges_replace_all(source, std::slice::from_ref(&change), true).unwrap();
    assert_eq!(updated, expected);
    assert_eq!(ranges.len(), 2);
    for (start, end) in ranges {
        assert_eq!(&updated[start..end], "changed");
    }
    change.replace_all = true;
    assert_eq!(text_edits(source, &[change]).unwrap(), expected);
}

#[test]
fn unicode_fallback_counts_overlaps_but_replace_all_skips_them() {
    let source = "中———尾";
    let mut change = edit("--");
    change.line_hint = Some(1);
    let message = text_edits(source, std::slice::from_ref(&change)).unwrap_err().to_string();
    assert!(message.contains("ambiguous"), "{message}");
    change.replace_all = true;
    assert_eq!(text_edits(source, &[change]).unwrap(), "中changed—尾");
}

#[test]
fn unicode_fallback_keeps_chinese_punctuation_distinct() {
    for (source, anchor) in [("甲，乙", "甲,乙"), ("甲：乙", "甲:乙")] {
        let message = error(source, anchor);
        assert!(message.contains("not found"), "{message}");
    }
}

#[test]
fn unicode_fallback_never_overrides_an_exact_match() {
    let source = "甲 “hello” — x\n乙 \"hello\" - x\n";
    let mut change = edit("\"hello\" - x");
    change.line_hint = Some(1);
    let expected = "甲 “hello” — x\n乙 changed\n";
    assert_eq!(text_edits(source, std::slice::from_ref(&change)).unwrap(), expected);
    change.replace_all = true;
    assert_eq!(text_edits(source, &[change]).unwrap(), expected);
}

#[test]
fn unicode_fallback_does_not_override_trimmed_context() {
    let source = "let previous_value = 1;\ncontext — one\n";
    let mut change = edit("let previous_value = 1;\ncontext - one\n");
    change.new_text = "let next_value = 2;\ncontext - one\n".into();
    assert_eq!(text_edits(source, std::slice::from_ref(&change)).unwrap(),
               "let next_value = 2;\ncontext — one\n");
    change.replace_all = true;
    assert_eq!(text_edits(source, &[change]).unwrap(),
               "let next_value = 2;\ncontext - one\n");
}

#[test]
fn old_text_preview_escapes_control_characters_once() {
    let anchor = "old\r\nnew\t\"quote\"\\n";
    let expected = r#""old\r\nnew\t\"quote\"\\n""#;
    assert_eq!(old_text_preview(anchor), expected);
    let message = error("another file", anchor);
    assert!(message.contains(expected), "{message}");
    assert!(!message.contains(r"old\\r\\n"), "{message}");

    let long = "é".repeat(80) + "\nlast";
    assert_eq!(old_text_preview(&long), format!("\"{}\"…", "é".repeat(80)));
}

#[test]
fn a_missing_anchor_shows_the_closest_lines_of_the_file() {
    let source = "fn a() {\n    let x = 1;\n    let y = 2;\n    return x + y;\n}\n\nfn b() {}\n";
    let message = error(source, "    let x = 1;\n    let y = 3;\n    return x + y;");
    assert!(message.contains("no edits applied") && message.contains("lines in the file now are 1-5"), "{message}");
    assert!(message.contains("3|    let y = 2;") && message.contains("Copy old_text exactly"), "{message}");
    let typo = error("const x = 2;\nconst y = 3;\n", "const x = 1;");
    assert!(typo.contains("1|const x = 2;"), "{typo}");
    let unrelated = error(source, "nothing like this");
    assert!(unrelated.contains("no line of it appears in the file") && unrelated.contains("nothing like this") && !unrelated.contains("|"), "{unrelated}");
    let quoted = error(source, "\"mentioned\"");
    assert!(quoted.contains("mentioned") && quoted.contains("no line of it appears in the file"), "{quoted}");
}

#[test]
fn an_ambiguous_anchor_says_where_it_occurs() {
    let message = error("x = 1;\ny = 2;\nx = 1;\n", "x = 1;");
    assert!(message.contains("it occurs 2 times, at lines 1, 3") && message.contains("supply more surrounding text"), "{message}");
    assert!(error("aa;\n", "a").contains("at line 1"));
}

#[test]
fn line_hint_requires_unique_nearby_match_with_clear_margin() {
    let source = format!("anchor\n{}anchor\n", "skip\n".repeat(39));
    let mut change = edit("anchor");
    for hint in [None, Some(0), Some(21), Some(24), Some(72)] {
        change.line_hint = hint;
        let err = text_edits(&source, std::slice::from_ref(&change)).unwrap_err();
        assert!(err.to_string().contains("lines 1, 41"), "{err}");
    }
    change.line_hint = Some(41);
    let modified = text_edits(&source, std::slice::from_ref(&change)).unwrap();
    assert!(modified.starts_with("anchor\n") && modified.ends_with("changed\n"));
    change.line_hint = Some(usize::MAX);
    assert_eq!(text_edits("anchor", &[change]).unwrap(), "changed");
    assert!(error("aaa", "aa").contains("ambiguous"));

    // Exact line_hint on a unique line disambiguates even when another match is <10 lines away.
    let nearby = "a\ntarget\nc\nd\ne\nf\ng\nh\ntarget\nz\n";
    let mut exact = edit("target");
    exact.line_hint = Some(2);
    let updated = text_edits(nearby, &[exact]).unwrap();
    assert_eq!(updated, "a\nchanged\nc\nd\ne\nf\ng\nh\ntarget\nz\n");

    // Two occurrences on the exact same line remain ambiguous even with exact line_hint.
    let same_line = "target and target\n";
    let mut dup_line = edit("target");
    dup_line.line_hint = Some(1);
    assert!(text_edits(same_line, &[dup_line]).unwrap_err().to_string().contains("ambiguous"));
}

#[test]
fn changed_preview_merges_hunks_and_keeps_line_numbers() {
    let source = (1..=20).map(|line| format!("line {line}")).collect::<Vec<_>>().join("\n");
    let preview = preview_for_line_ranges(&source, &[(2, 2), (7, 8)]);
    assert!(preview.contains("L1|line 1"));
    assert!(preview.contains("L13|line 13"));
    assert!(!preview.contains("L14|line 14"));
}

#[test]
fn changed_preview_has_a_hard_character_limit() {
    let source = (1..=100).map(|line| format!("{line}: {}", "x".repeat(100))).collect::<Vec<_>>().join("\n");
    let preview = preview_for_line_ranges(&source, &[(1, 100)]);
    assert!(preview.chars().count() <= 4000, "preview too long: {}", preview.chars().count());
    assert!(preview.ends_with('…'));
}

#[test]
fn text_edit_ranges_point_into_the_updated_file() {
    let (updated, ranges) = text_edits_with_ranges(
        "one\ntwo\nthree\nfour\n",
        &[crate::tools::TextEdit { old_text: "two".into(), new_text: "TWO\nTWO-B".into(), ..Default::default() }],
    ).unwrap();
    assert_eq!(updated, "one\nTWO\nTWO-B\nthree\nfour\n");
    assert_eq!(preview_for_byte_ranges(&updated, &ranges).lines().next(), Some("L1|one"));
    assert!(preview_for_byte_ranges(&updated, &ranges).contains("L3|TWO-B"));
}
#[test]
fn replace_all_updates_every_matching_anchor() {
    let edits = [crate::tools::TextEdit { old_text: "let value = 1;".into(), new_text: "let value = 2;".into(), ..Default::default() }];
    let (updated, ranges) = text_edits_with_ranges_replace_all(
        "let value = 1;\nlet value = 1;\n",
        &edits,
        true,
    ).unwrap();
    assert_eq!(updated, "let value = 2;\nlet value = 2;\n");
    assert_eq!(ranges.len(), 2);
}

#[test]
fn per_edit_replace_all_works_when_top_level_flag_is_false() {
    let edits = [
        crate::tools::TextEdit { old_text: "foo".into(), new_text: "bar".into(), replace_all: true, ..Default::default() },
        crate::tools::TextEdit { old_text: "only_once".into(), new_text: "ONCE".into(), ..Default::default() },
    ];
    let (updated, ranges) = text_edits_with_ranges_replace_all(
        "foo\nonly_once\nfoo\n",
        &edits,
        false,
    ).unwrap();
    assert_eq!(updated, "bar\nONCE\nbar\n");
    assert_eq!(ranges.len(), 3);
}

#[test]
fn line_replacement_mismatch_reports_actual_and_shifted_lines() {
    let source = "alpha\nbeta\ngamma\ndelta\n";
    let shifted = line_replacement(source, 3, 3, "BETA", Some("beta"))
        .unwrap_err()
        .to_string();
    assert!(
        shifted.contains("expected_old_text did not match the selected line range (3-3)"),
        "{shifted}"
    );
    assert!(
        shifted.contains("exact expected_old_text is now at lines 2-2"),
        "{shifted}"
    );
    assert!(shifted.contains("3|gamma"), "{shifted}");

    let missing = line_replacement(source, 2, 3, "X", Some("not here"))
        .unwrap_err()
        .to_string();
    assert!(missing.contains("2|beta") && missing.contains("3|gamma"), "{missing}");
    assert!(!missing.contains("exact expected_old_text is now at"), "{missing}");
}

#[test]
fn sequential_edits_allow_adjacent_shared_anchors_and_chained_changes() {
    let source = "fn a() {\n    let x = 1;\n}\n";
    let edits = [
        crate::tools::TextEdit {
            old_text: "    let x = 1;\n}".into(),
            new_text: "    let x = 2;\n    let y = 3;\n}".into(),
            ..Default::default()
        },
        crate::tools::TextEdit {
            old_text: "    let y = 3;\n}".into(),
            new_text: "    let y = 4;\n    let z = 5;\n}".into(),
            ..Default::default()
        },
    ];
    let (updated, ranges) = text_edits_with_ranges(source, &edits).unwrap();
    assert_eq!(updated, "fn a() {\n    let x = 2;\n    let y = 4;\n    let z = 5;\n}\n");
    let preview = preview_for_byte_ranges(&updated, &ranges);
    assert!(preview.contains("L2|    let x = 2;"), "{preview}");
    assert!(preview.contains("L4|    let z = 5;"), "{preview}");
}

#[test]
fn trailing_whitespace_fallback_matches_unique_lines_without_masking_ambiguity() {
    let source = "fn run() {   \n    let a = 1;  \n}\n";
    let edits = [crate::tools::TextEdit {
        old_text: "fn run() {\n    let a = 1;\n}".into(),
        new_text: "fn run() {\n    let a = 2;\n}".into(),
        ..Default::default()
    }];
    let updated = text_edits(source, &edits).unwrap();
    assert_eq!(updated, "fn run() {\n    let a = 2;\n}\n");

    let dup = "let x = 1;  \nlet x = 1;\t\n";
    let err = text_edits(dup, &[edit("let x = 1;")]).unwrap_err().to_string();
    assert!(err.contains("ambiguous"), "{err}");
}

const DECLARATION: &str = "declare module '@deepseek-ai/cordis' { interface Context { pluginHost: PluginHost } }";

#[test]
fn trimmed_context_fallback_heals_single_char_typo_in_unchanged_prefix_without_corrupting_syntax() {
    let prefix = "  })\n}\n";
    let mut change = edit(&format!("  }}\n}}\n{DECLARATION}"));
    change.new_text = "  }\n}".into();
    for ending in ["", "\n", "\n// next line\n"] {
        let source = format!("{prefix}{DECLARATION}{ending}");
        let (updated, ranges) = text_edits_with_ranges(&source, std::slice::from_ref(&change)).unwrap();
        assert_eq!(updated, format!("{prefix}{}", ending.strip_prefix('\n').unwrap_or(ending)));
        assert_eq!(ranges, vec![(prefix.len(), prefix.len())]);
    }
}

#[test]
fn trimmed_context_fallback_heals_typo_in_unchanged_suffix_with_crlf() {
    let source = "  const previousValue = 1;\r\n  });\r\n}\r\n";
    let mut change = edit("  const previousValue = 1;\n  };\n}\n");
    change.new_text = "  const nextValue = 2;\n  const anotherValue = 3;\n  };\n}\n".into();
    assert_eq!(text_edits(source, &[change]).unwrap(),
               "  const nextValue = 2;\r\n  const anotherValue = 3;\r\n  });\r\n}\r\n");
}

#[test]
fn trimmed_context_fallback_rejects_trivial_short_core_old() {
    for core in ["}", "break;"] {
        let mut change = edit(&format!("  }}\n{core}"));
        change.new_text = "  }".into();
        let source = format!("  }})\n{core}\n");
        assert!(matches!(text_edits(&source, &[change]), Err(ToolError::IndexedEdit { index: 0, .. })));
    }
}

#[test]
fn trimmed_context_fallback_rejects_ambiguous_core_old_without_line_hint() {
    let source = format!("  }})\n{DECLARATION}\n  }})\n{DECLARATION}\n");
    let mut change = edit(&format!("  }}\n{DECLARATION}"));
    change.new_text = "  }".into();
    for hint in [None, Some(0), Some(2)] {
        change.line_hint = hint;
        assert!(text_edits(&source, std::slice::from_ref(&change)).is_err(), "hint {hint:?}");
    }
    change.line_hint = Some(3);
    assert_eq!(text_edits(&source, &[change]).unwrap(), format!("  }})\n{DECLARATION}\n  }})\n"));
}

#[test]
fn trimmed_context_fallback_rejects_unrelated_surrounding_context() {
    let mut change = edit(&format!("openSession();\n{DECLARATION}"));
    change.new_text = "openSession();".into();
    for source in [format!("########\n{DECLARATION}\n"), format!("{DECLARATION}\n")] {
        assert!(text_edits(&source, std::slice::from_ref(&change)).is_err());
    }
}

#[test]
fn trimmed_context_fallback_requires_whole_lines_and_is_disabled_for_replace_all() {
    let mut change = edit(&format!("  }}\n{DECLARATION}"));
    change.new_text = "  }".into();
    let substring = format!("  }})\n// {DECLARATION}\n");
    assert!(text_edits(&substring, std::slice::from_ref(&change)).is_err());
    let source = format!("  }})\n{DECLARATION}\n");
    assert!(text_edits_with_ranges_replace_all(&source, std::slice::from_ref(&change), true).is_err());
    change.replace_all = true;
    assert!(text_edits(&source, &[change]).is_err());
}

#[test]
fn line_replacement_supports_pure_insert_when_end_equals_start_minus_one() {
    let source = "alpha\nbeta\ngamma\n";
    // Insert before line 2 (start=2, end=1)
    assert_eq!(
        line_replacement(source, 2, 1, "inserted", None).unwrap(),
        "alpha\ninserted\nbeta\ngamma\n"
    );
    // Prepend before line 1 (start=1, end=0)
    assert_eq!(
        line_replacement(source, 1, 0, "header\n", None).unwrap(),
        "header\nalpha\nbeta\ngamma\n"
    );
    // Append after last line when file ends with newline (start=4, end=3)
    assert_eq!(
        line_replacement(source, 4, 3, "delta", None).unwrap(),
        "alpha\nbeta\ngamma\ndelta\n"
    );
    // Append after last line when file has no trailing newline
    assert_eq!(
        line_replacement("alpha\nbeta", 3, 2, "gamma", None).unwrap(),
        "alpha\nbeta\ngamma"
    );
    // Pure insert into empty file (start=1, end=0)
    assert_eq!(
        line_replacement("", 1, 0, "first\n", None).unwrap(),
        "first\n"
    );
    // CRLF preservation
    assert_eq!(
        line_replacement("a\r\nb\r\n", 2, 1, "x\ny", None).unwrap(),
        "a\r\nx\r\ny\r\nb\r\n"
    );
    // expected_old_text: empty matches, non-empty fails with clear message
    assert_eq!(
        line_replacement(source, 2, 1, "ok", Some("")).unwrap(),
        "alpha\nok\nbeta\ngamma\n"
    );
    let mismatch = line_replacement(source, 2, 1, "ok", Some("beta"))
        .unwrap_err()
        .to_string();
    assert!(mismatch.contains("empty insertion before line 2"), "{mismatch}");

    // Inverted ranges with end < start - 1 or out-of-bounds remain invalid
    for (start, end) in [(0, 0), (3, 1), (2, 0), (5, 4)] {
        let err = line_replacement(source, start, end, "x", None).unwrap_err();
        assert!(
            matches!(err, ToolError::InvalidLineRange { .. }),
            "expected InvalidLineRange for ({start}, {end}), got {err}"
        );
    }
    assert!(matches!(
        line_replacement("", 2, 1, "x", None).unwrap_err(),
        ToolError::InvalidLineRange { start: 2, end: 1 }
    ));
}

#[test]
fn indent_shifted_fallback_matches_go_tab_shift_and_reindents_new_text() {
    let source = concat!(
        "func run() {\n",
        "\tfor index := range records {\n",
        "\t\trecords[index].ChunkOrder = order\n",
        "\t\textra[\"page_start\"] = *records[index].PageStart\n",
        "\t\textra[\"page_end\"] = *records[index].PageEnd\n",
        "\t}\n",
        "}\n",
    );
    // Model miscounted 3 leading tabs instead of 2 on both old_text and new_text.
    let edits = [crate::tools::TextEdit {
        old_text: "\t\t\textra[\"page_start\"] = *records[index].PageStart\n\t\t\textra[\"page_end\"] = *records[index].PageEnd".into(),
        new_text: concat!(
            "\t\t\tif records[index].PageStart != nil {\n",
            "\t\t\t\textra[\"page_start\"] = *records[index].PageStart\n",
            "\t\t\t}\n",
            "\t\t\tif records[index].PageEnd != nil {\n",
            "\t\t\t\textra[\"page_end\"] = *records[index].PageEnd\n",
            "\t\t\t}",
        )
        .into(),
        ..Default::default()
    }];
    let updated = text_edits(source, &edits).unwrap();
    let expected = concat!(
        "func run() {\n",
        "\tfor index := range records {\n",
        "\t\trecords[index].ChunkOrder = order\n",
        "\t\tif records[index].PageStart != nil {\n",
        "\t\t\textra[\"page_start\"] = *records[index].PageStart\n",
        "\t\t}\n",
        "\t\tif records[index].PageEnd != nil {\n",
        "\t\t\textra[\"page_end\"] = *records[index].PageEnd\n",
        "\t\t}\n",
        "\t}\n",
        "}\n",
    );
    assert_eq!(updated, expected);
}

#[test]
fn indent_shifted_fallback_converts_spaces_to_tabs_and_preserves_safety_guards() {
    let go_source = "func f() {\n\tfor i := 0; i < n; i++ {\n\t\tif ok {\n\t\t\tdoWork()\n\t\t}\n\t}\n}\n";
    // Model wrote 8/12 spaces instead of 2/3 tabs.
    let space_edit = [crate::tools::TextEdit {
        old_text: "        if ok {\n            doWork()\n        }".into(),
        new_text: "        if ok {\n            doWork()\n            logDone()\n        }".into(),
        ..Default::default()
    }];
    let updated = text_edits(go_source, &space_edit).unwrap();
    assert_eq!(
        updated,
        "func f() {\n\tfor i := 0; i < n; i++ {\n\t\tif ok {\n\t\t\tdoWork()\n\t\t\tlogDone()\n\t\t}\n\t}\n}\n"
    );

    // Safety 1: Ambiguous shifted matches still fail unless disambiguated by line_hint.
    let dup_source = "fn f() {\n\ta()\n\tb()\n\ta()\n\tb()\n}\n";
    let dup_edit = crate::tools::TextEdit {
        old_text: "\t\ta()\n\t\tb()".into(),
        new_text: "\t\tc()".into(),
        ..Default::default()
    };
    assert!(
        text_edits(dup_source, std::slice::from_ref(&dup_edit))
            .unwrap_err()
            .to_string()
            .contains("ambiguous")
    );
    let mut hinted = dup_edit;
    hinted.line_hint = Some(4);
    assert_eq!(
        text_edits(dup_source, &[hinted]).unwrap(),
        "fn f() {\n\ta()\n\tb()\n\tc()\n}\n"
    );

    // Safety 2: Refuse if new_text un-indents below old_base (e.g. Python out-of-block edit).
    let py_source = "def f():\n    if cond:\n        x = 1\n        y = 2\n";
    let unsafe_py = [crate::tools::TextEdit {
        old_text: "            x = 1\n            y = 2".into(),
        new_text: "    return x + y".into(),
        ..Default::default()
    }];
    assert!(
        text_edits(py_source, &unsafe_py)
            .unwrap_err()
            .to_string()
            .contains("old_text not found")
    );

    // Safety 3: Refuse if relative indentation between lines differs.
    let bad_rel = [crate::tools::TextEdit {
        old_text: "    if cond:\n    x = 1".into(),
        new_text: "    if cond:\n    x = 2".into(),
        ..Default::default()
    }];
    assert!(
        text_edits(py_source, &bad_rel)
            .unwrap_err()
            .to_string()
            .contains("old_text not found")
    );
}

#[test]
fn cross_platform_path_helpers_strip_verbatim_and_normalize_separators() {
    assert_eq!(
        display_path(Path::new(r"\\?\D:\enterpriseProject\demo")),
        r"D:\enterpriseProject\demo"
    );
    assert_eq!(
        display_path(Path::new(r"\\?\UNC\server\share\file.txt")),
        r"\\server\share\file.txt"
    );
    assert_eq!(
        display_path(Path::new("/Users/dev/project")),
        "/Users/dev/project"
    );
    // Windows path components are only parsed by std::path on Windows.
    #[cfg(windows)]
    {
        assert_eq!(
            display_relative_or_abs(
                Path::new(r"\\?\D:\proj"),
                Path::new(r"\\?\D:\proj\src\main.rs")
            ),
            "src/main.rs"
        );
        assert_eq!(
            display_relative_or_abs(
                Path::new(r"\\?\D:\proj"),
                Path::new(r"D:\proj\src\main.rs")
            ),
            "src/main.rs"
        );
    }
    assert_eq!(
        display_relative_or_abs(
            Path::new(r"\\?\D:\proj"),
            Path::new(r"\\?\E:\other\tool.exe")
        ),
        r"E:\other\tool.exe"
    );

    let root = std::env::temp_dir().join(format!(
        "file-edit-xplat-{}",
        crate::server::agent_service::uuid_like()
    ));
    fs::create_dir_all(root.join("sub")).unwrap();
    let existing = root.join("sub").join("a.txt");
    fs::write(&existing, "line1\r\nline2\r\n").unwrap();

    let p_fwd = workspace_path(&root, "sub/a.txt").unwrap();
    assert_eq!(p_fwd, existing.canonicalize().unwrap());

    // New nested path under a canonical root must not mix `/` inside Windows `\\?\` verbatim paths.
    let p_new = workspace_path(&root, "new_dir/nested/b.txt").unwrap();
    #[cfg(windows)]
    assert!(
        !p_new.to_string_lossy().contains('/'),
        "verbatim path must not contain forward slashes: {}",
        p_new.display()
    );
    fs::create_dir_all(p_new.parent().unwrap()).unwrap();
    fs::write(&p_new, "ok").unwrap();
    assert_eq!(display_relative_or_abs(&root.canonicalize().unwrap(), &p_new), "new_dir/nested/b.txt");

    // CRLF preservation across line_replacement and text_edits.
    let updated = line_replacement("a\r\nb\r\nc\r\n", 2, 2, "B1\nB2", Some("b")).unwrap();
    assert_eq!(updated, "a\r\nB1\r\nB2\r\nc\r\n");

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn text_edits_line_range_supports_multi_range_descending_insert_crlf_and_safety_checks() {
    // 1. Multi-range edits in ascending order are applied descending so earlier edits never shift later line numbers!
    let edits: Vec<crate::tools::TextEdit> = serde_json::from_value(serde_json::json!([
        { "start_line": 2, "end_line": 3, "replacement": "TWO_A\nTWO_B\nTWO_C" },
        { "start_line": 5, "end_line": 6, "new_text": "FIVE_SIX", "old_text": "five\nsix" }
    ]))
    .unwrap();
    let source = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";
    let (updated, ranges) = text_edits_with_ranges(source, &edits).unwrap();
    assert_eq!(updated, "one\nTWO_A\nTWO_B\nTWO_C\nfour\nFIVE_SIX\nseven\n");
    let preview = preview_for_byte_ranges(&updated, &ranges);
    assert!(preview.contains("L2|TWO_A") && preview.contains("L6|FIVE_SIX"), "{preview}");

    // 2. Pure insertion via end_line == start_line - 1 + CRLF preservation.
    let insert_edits: Vec<crate::tools::TextEdit> = serde_json::from_value(serde_json::json!([
        { "start_line": 2, "end_line": 1, "replacement": "inserted_a\ninserted_b" },
        { "start_line": 3, "end_line": 3, "replacement": "THREE" }
    ]))
    .unwrap();
    let (crlf_out, _) = text_edits_with_ranges("one\r\ntwo\r\nthree\r\n", &insert_edits).unwrap();
    assert_eq!(crlf_out, "one\r\ninserted_a\r\ninserted_b\r\ntwo\r\nTHREE\r\n");

    // 3. Overlapping line ranges are rejected cleanly with edit_index.
    let overlapping: Vec<crate::tools::TextEdit> = serde_json::from_value(serde_json::json!([
        { "start_line": 2, "end_line": 4, "replacement": "A" },
        { "start_line": 4, "end_line": 5, "replacement": "B" }
    ]))
    .unwrap();
    let err = text_edits(source, &overlapping).unwrap_err().to_string();
    assert!(err.contains("overlaps"), "{err}");

    // 4. Optional old_text mismatch fails safely without mutating.
    let mismatch: Vec<crate::tools::TextEdit> = serde_json::from_value(serde_json::json!([
        { "start_line": 2, "end_line": 2, "old_text": "wrong_line", "replacement": "X" }
    ]))
    .unwrap();
    let err = text_edits(source, &mismatch).unwrap_err().to_string();
    assert!(err.contains("expected_old_text did not match"), "{err}");

    // 5. Missing partner (start_line without end_line) is rejected.
    let partial: Vec<crate::tools::TextEdit> = serde_json::from_value(serde_json::json!([
        { "start_line": 2, "replacement": "X" }
    ]))
    .unwrap();
    let err = text_edits(source, &partial).unwrap_err().to_string();
    assert!(err.contains("must both be provided"), "{err}");
}

#[test]
fn collapsed_ws_fallback_recovers_formatter_wrapped_and_spacing_mismatches() {
    // 1. Single-line println! old_text vs rustfmt-wrapped 5-line println! (preserves 8-space indent, no doubling).
    let wrapped_println = concat!(
        "    #[test]\n",
        "    fn demo() {\n",
        "        println!(\n",
        "            \"PHYS TEST tags={:?} profile={:?}\",\n",
        "            Jieba::new().tag(\"钢板滚烫\", false),\n",
        "            s.profile(\"钢板\")\n",
        "        );\n",
        "        assert!(s.profile(\"钢板\")[0] > 0.);\n",
        "    }\n",
    );
    let edit_println = [crate::tools::TextEdit {
        old_text: "        println!(\"PHYS TEST tags={:?} profile={:?}\", Jieba::new().tag(\"钢板滚烫\", false), s.profile(\"钢板\"));".into(),
        new_text: "        println!(\n            \"PHYS TEST tags={:?} polarity={:?}\",\n            Jieba::new().tag(\"钢板滚烫\", false),\n            exact_polarity(\"滚烫\"),\n        );".into(),
        ..Default::default()
    }];
    let updated = text_edits(wrapped_println, &edit_println).unwrap();
    assert_eq!(
        updated,
        concat!(
            "    #[test]\n",
            "    fn demo() {\n",
            "        println!(\n",
            "            \"PHYS TEST tags={:?} polarity={:?}\",\n",
            "            Jieba::new().tag(\"钢板滚烫\", false),\n",
            "            exact_polarity(\"滚烫\"),\n",
            "        );\n",
            "        assert!(s.profile(\"钢板\")[0] > 0.);\n",
            "    }\n",
        )
    );

    // 2. Single-line chained call without leading indent vs rustfmt-wrapped 3-line call.
    let wrapped_chain = concat!(
        "    fn build() {\n",
        "        let profiles = evidence\n",
        "            .into_iter()\n",
        "            .filter_map(|(word, votes)| {\n",
        "                Some((word, votes))\n",
        "            });\n",
        "    }\n",
    );
    let edit_chain = [crate::tools::TextEdit {
        old_text: "let profiles = evidence.into_iter().filter_map(|(word, votes)| {".into(),
        new_text: "let profiles = evidence\n            .into_iter()\n            .filter_map(|(word, votes)| {\n                if skip(&word) { return None; }".into(),
        ..Default::default()
    }];
    let updated_chain = text_edits(wrapped_chain, &edit_chain).unwrap();
    assert!(
        updated_chain.contains("        let profiles = evidence\n            .into_iter()\n            .filter_map(|(word, votes)| {\n                if skip(&word) { return None; }\n"),
        "{updated_chain}"
    );

    // 3. rustfmt-wrapped array & use list with trailing comma before newline + closing delimiter.
    let wrapped_list = concat!(
        "use crate::kernel::{\n",
        "    DbApiPage, DbDialect, build_delete, build_insert,\n",
        "};\n",
        "fn f() {\n",
        "    for word in [\n",
        "        \"琼玛\",\n",
        "        \"菲索拉\",\n",
        "        \"三角形\",\n",
        "    ] {\n",
        "        check(word);\n",
        "    }\n",
        "}\n",
    );
    let edit_list = [
        crate::tools::TextEdit {
            old_text: "use crate::kernel::{DbApiPage, DbDialect, build_delete, build_insert};".into(),
            new_text: "use crate::kernel::{DbApiPage, DbDialect, build_delete, build_insert, build_update};".into(),
            ..Default::default()
        },
        crate::tools::TextEdit {
            old_text: "    for word in [\"琼玛\", \"菲索拉\", \"三角形\"] {".into(),
            new_text: "    for word in NEUTRAL_AUDIT_WORDS {".into(),
            ..Default::default()
        },
    ];
    let updated_list = text_edits(wrapped_list, &edit_list).unwrap();
    assert!(updated_list.contains("build_update};"), "{updated_list}");
    assert!(updated_list.contains("    for word in NEUTRAL_AUDIT_WORDS {\n"), "{updated_list}");

    // 4. Intra-line spacing difference (e.g. `|(&a,b)|` vs `|(&a, b)|`) + CRLF preservation.
    let spacing_src = "fn check() {\r\n    let retained = after.iter().zip(old).all(|(&a, b)| a >= b);\r\n}\r\n";
    let edit_spacing = [crate::tools::TextEdit {
        old_text: "    let retained = after.iter().zip(old).all(|(&a,b)| a >= b);".into(),
        new_text: "    let retained = after.iter().zip(old).all(|(&a, b)| a >= b && a.is_finite());".into(),
        ..Default::default()
    }];
    let updated_spacing = text_edits(spacing_src, &edit_spacing).unwrap();
    assert_eq!(
        updated_spacing,
        "fn check() {\r\n    let retained = after.iter().zip(old).all(|(&a, b)| a >= b && a.is_finite());\r\n}\r\n"
    );
}

#[test]
fn collapsed_ws_fallback_preserves_safety_guards() {
    // 1. Inside double-quoted strings, internal whitespace differences must NOT match.
    let str_src = "let msg = \"hello   world from rust\";\n";
    let str_edit = [crate::tools::TextEdit {
        old_text: "let msg = \"hello world from rust\";".into(),
        new_text: "let msg = \"changed\";".into(),
        ..Default::default()
    }];
    assert!(text_edits(str_src, &str_edit).unwrap_err().to_string().contains("old_text not found"));

    // 2. Single-line Python 1-tuple `(item_value,)` must NOT match `(item_value)`.
    let py_tuple = "result_pair = (item_value_long,)\n";
    let tuple_edit = [crate::tools::TextEdit {
        old_text: "result_pair = (item_value_long)".into(),
        new_text: "result_pair = None".into(),
        ..Default::default()
    }];
    assert!(text_edits(py_tuple, &tuple_edit).unwrap_err().to_string().contains("old_text not found"));

    // 3. Short anchors (< 12 non-whitespace chars) must NOT trigger collapsed-ws fallback.
    let short_src = "fn f() {\n    let x = a(\n        b,\n    );\n}\n";
    let short_edit = [crate::tools::TextEdit {
        old_text: "let x = a(b);".into(),
        new_text: "let x = c;".into(),
        ..Default::default()
    }];
    assert!(text_edits(short_src, &short_edit).unwrap_err().to_string().contains("old_text not found"));

    // 4. Pure-whitespace / formatter-only edits must NOT silently clobber.
    let pure_ws_src = "fn check() {\n    let retained = after.iter().zip(old).all(|(&a, b)| a >= b);\n}\n";
    let pure_ws_edit = [crate::tools::TextEdit {
        old_text: "    let retained = after.iter().zip(old).all(|(&a,b)| a >= b);".into(),
        new_text: "    let retained = after.iter().zip(old).all(|(&a, b)| a >= b);".into(),
        ..Default::default()
    }];
    assert!(text_edits(pure_ws_src, &pure_ws_edit).unwrap_err().to_string().contains("old_text not found"));

    // 5. Ambiguous collapsed-ws matches fail unless disambiguated by line_hint.
    let dup_src = concat!(
        "fn first() {\n",
        "    let retained = after\n",
        "        .iter()\n",
        "        .all(|(&a, b)| a >= b);\n",
        "}\n",
        "fn second() {\n",
        "    let retained = after\n",
        "        .iter()\n",
        "        .all(|(&a, b)| a >= b);\n",
        "}\n",
    );
    let dup_edit = crate::tools::TextEdit {
        old_text: "    let retained = after.iter().all(|(&a,b)| a >= b);".into(),
        new_text: "    let retained = true;".into(),
        ..Default::default()
    };
    assert!(
        text_edits(dup_src, std::slice::from_ref(&dup_edit))
            .unwrap_err()
            .to_string()
            .contains("ambiguous")
    );
    let mut hinted = dup_edit;
    hinted.line_hint = Some(7);
    let updated = text_edits(dup_src, &[hinted]).unwrap();
    assert!(updated.contains("fn first() {\n    let retained = after\n"));
    assert!(updated.contains("fn second() {\n    let retained = true;\n"));
}

#[test]
fn ast_symbol_replace_insert_and_scoped_edit_inside_work_across_languages() {
    use crate::tools::SymbolEditMode;

    // 1. Rust: `edit_inside` scopes identical `return 0;` to the named method without ambiguity
    let rust_src = concat!(
        "pub struct Worker;\n",
        "impl Worker {\n",
        "    pub fn alpha(&self) -> i32 {\n",
        "        return 0;\n",
        "    }\n",
        "    pub fn beta(&self) -> i32 {\n",
        "        return 0;\n",
        "    }\n",
        "}\n",
    );
    let (updated, _) = text_edits_for_path(
        Some(Path::new("src/worker.rs")),
        rust_src,
        &[crate::tools::TextEdit {
            symbol: Some("Worker::beta".into()),
            old_text: "return 0;".into(),
            new_text: "return 42;".into(),
            ..Default::default()
        }],
        false,
    )
    .unwrap();
    assert!(updated.contains("fn alpha(&self) -> i32 {\n        return 0;"));
    assert!(updated.contains("fn beta(&self) -> i32 {\n        return 42;"));

    // 2. Rust: whole-symbol `replace` + `insert_after`
    let (updated2, _) = text_edits_for_path(
        Some(Path::new("src/worker.rs")),
        &updated,
        &[
            crate::tools::TextEdit {
                symbol: Some("Worker::alpha".into()),
                new_text: "    pub fn alpha(&self) -> i32 {\n        100\n    }".into(),
                ..Default::default()
            },
            crate::tools::TextEdit {
                symbol: Some("Worker::beta".into()),
                symbol_mode: Some(SymbolEditMode::InsertAfter),
                new_text: "    pub fn gamma(&self) -> i32 { 7 }".into(),
                ..Default::default()
            },
        ],
        false,
    )
    .unwrap();
    assert!(updated2.contains("pub fn alpha(&self) -> i32 {\n        100\n    }"));
    assert!(updated2.contains("pub fn gamma(&self) -> i32 { 7 }"));

    // 3. TypeScript & Python symbol replacement
    let ts_src = "export class Api {\n  ping(): string {\n    return 'old';\n  }\n}\n";
    let (ts_out, _) = text_edits_for_path(
        Some(Path::new("src/api.ts")),
        ts_src,
        &[crate::tools::TextEdit {
            symbol: Some("Api.ping".into()),
            new_text: "  ping(): string {\n    return 'pong';\n  }".into(),
            ..Default::default()
        }],
        false,
    )
    .unwrap();
    assert!(ts_out.contains("return 'pong';"));

    let py_src = "class Job:\n    def run(self):\n        return 1\n";
    let (py_out, _) = text_edits_for_path(
        Some(Path::new("job.py")),
        py_src,
        &[crate::tools::TextEdit {
            symbol: Some("Job.run".into()),
            old_text: "return 1".into(),
            new_text: "return 2".into(),
            ..Default::default()
        }],
        false,
    )
    .unwrap();
    assert!(py_out.contains("return 2"));
}

#[test]
fn hashline_anchors_verify_auto_relocate_on_drift_and_reject_mismatches() {
    let original = "line_a\nlet target_val = compute(123);\nlet tail_val = 999;\n";
    let h_target = line_hash("let target_val = compute(123);");
    let h_tail = line_hash("let tail_val = 999;");

    // Exact anchor match
    let (res, _) = text_edits_for_path(
        None,
        original,
        &[crate::tools::TextEdit {
            start_anchor: Some(format!("2#{h_target}")),
            end_anchor: Some(format!("3#{h_tail}")),
            new_text: "let target_val = compute(456);\nlet tail_val = 1000;".into(),
            ..Default::default()
        }],
        false,
    )
    .unwrap();
    assert!(res.contains("compute(456)"));
    assert!(res.contains("tail_val = 1000"));

    // Drifted file (+3 prepended lines): stale line number `2#<hash>` still auto-relocates uniquely!
    let drifted = format!("// prepended 1\n// prepended 2\n// prepended 3\n{original}");
    let (relocated, _) = text_edits_for_path(
        None,
        &drifted,
        &[crate::tools::TextEdit {
            start_anchor: Some(format!("L2#{}", &h_target[..2])),
            new_text: "let target_val = relocated_ok();".into(),
            ..Default::default()
        }],
        false,
    )
    .unwrap();
    assert!(relocated.contains("relocated_ok()"));

    // Mismatched hash fails safely and shows actual hashed nearby lines
    let err = text_edits_for_path(
        None,
        original,
        &[crate::tools::TextEdit {
            start_anchor: Some("2#0000".into()),
            new_text: "boom".into(),
            ..Default::default()
        }],
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("did not match") && err.contains(&format!("L2#{h_target}|")));
}

#[test]
fn token_stream_fallback_handles_inline_comments_and_wrapping_with_guardrails() {
    // Source contains inline comments + multi-line wrapping + trailing comma that agent omitted in old_text
    let src = concat!(
        "fn setup() {\n",
        "    let cfg = Config::build(\n",
        "        /* host */ \"127.0.0.1\",\n",
        "        // default port\n",
        "        8080,\n",
        "    );\n",
        "}\n",
    );
    let (updated, _) = text_edits_for_path(
        Some(Path::new("src/cfg.rs")),
        src,
        &[crate::tools::TextEdit {
            old_text: "  let cfg = Config::build(\"127.0.0.1\", 8080);".into(),
            new_text: "  let cfg = Config::build(\"0.0.0.0\", 9090);".into(),
            ..Default::default()
        }],
        false,
    )
    .unwrap();
    // Auto-reindents to 4 spaces matching the target file!
    assert!(updated.contains("    let cfg = Config::build(\"0.0.0.0\", 9090);"));

    // Guardrail: short (<6 tokens) anchor must NOT match via token-stream fallback
    let short_err = text_edits_for_path(
        Some(Path::new("src/cfg.rs")),
        "fn f() {\n    let x = /* c */ 1;\n}\n",
        &[crate::tools::TextEdit {
            old_text: "let x = 1;".into(),
            new_text: "let x = 2;".into(),
            ..Default::default()
        }],
        false,
    );
    assert!(short_err.is_err());
}

#[test]
fn not_found_error_includes_enclosing_ast_symbol_hint() {
    let src = concat!(
        "pub struct Router;\n",
        "impl Router {\n",
        "    pub fn dispatch(&self, path: &str) -> bool {\n",
        "        let normalized = path.trim();\n",
        "        !normalized.is_empty()\n",
        "    }\n",
        "}\n",
    );
    let err = text_edits_for_path(
        Some(Path::new("src/router.rs")),
        src,
        &[crate::tools::TextEdit {
            old_text: "        let normalized = path.trim();\n        normalized.len() > 0".into(),
            new_text: "        true".into(),
            ..Default::default()
        }],
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("Inside AST symbol `Router::dispatch` (lines 3-6)"),
        "expected enclosing symbol hint, got: {err}"
    );
}
