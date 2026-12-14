use super::*;

fn state(range: Range<usize>, status: AnchorStatus) -> AnchorState {
    AnchorState {
        range_utf8: range,
        status,
    }
}

fn document(text: &str, range: Range<usize>, purpose: AnchorPurpose) -> Document {
    let mut doc = Document::new("doc".into(), text.to_owned());
    doc.add_anchor("anchor".into(), 0, purpose, range, 0..text.len())
        .unwrap();
    doc
}

fn edit(doc: &mut Document, range: Range<usize>, inserted: &str, group: &str) -> EditRecord {
    doc.apply_edit(TextEdit {
        document_id: doc.id().clone(),
        base_revision: doc.revision(),
        range_utf8: range,
        inserted: inserted.to_owned(),
        origin: EditOrigin::Input,
        undo_group: group.into(),
    })
    .unwrap()
}

fn anchor(doc: &Document) -> &Anchor {
    doc.anchor(&"anchor".into()).unwrap()
}

#[test]
fn boundary_and_overlap_matrix() {
    use AnchorStatus::*;
    // Old anchor is "4567" at [4,8). Replacement is deliberately not
    // always the same length as the removed portion.
    let cases = [
        (0..0, "XY", 6..10, Attached),
        (4..4, "XY", 6..10, Attached),
        (8..8, "XY", 4..8, Attached),
        (10..10, "XY", 4..8, Attached),
        (6..6, "XY", 4..10, Modified),
        (6..6, "", 4..8, Attached),
        (0..2, "X", 3..7, Attached),
        (2..4, "X", 3..7, Attached),
        (8..10, "X", 4..8, Attached),
        (9..10, "", 4..8, Attached),
        (2..6, "XY", 2..6, Modified),
        (2..6, "", 2..4, Modified),
        (6..10, "XYZ", 4..9, Modified),
        (6..10, "", 4..6, Modified),
        (5..7, "XYZ", 4..9, Modified),
        (5..7, "", 4..6, Modified),
        (4..6, "X", 4..7, Modified),
        (6..8, "X", 4..7, Modified),
        (4..8, "", 4..4, Detached),
        (2..10, "", 2..2, Detached),
        (4..8, "XYZ", 4..7, NeedsReview),
        (2..10, "XYZ", 2..5, NeedsReview),
        (4..10, "X", 4..5, NeedsReview),
        (2..8, "X", 2..3, NeedsReview),
    ];
    for (range, inserted, expected, status) in cases {
        let result = map_anchor(
            "0123456789ab",
            &state(4..8, Attached),
            AnchorPurpose::Annotation,
            range.clone(),
            inserted,
        )
        .unwrap();
        assert_eq!(
            result,
            state(expected, status),
            "edit {range:?} -> {inserted:?}"
        );
    }
}

#[test]
fn purposes_and_sticky_review() {
    for purpose in [
        AnchorPurpose::Annotation,
        AnchorPurpose::ExcerptSource,
        AnchorPurpose::EntityName,
        AnchorPurpose::ParagraphAssociation,
    ] {
        let expected = if purpose == AnchorPurpose::EntityName {
            AnchorStatus::NeedsReview
        } else {
            AnchorStatus::Modified
        };
        let mut doc = document("0123456789", 2..8, purpose);
        edit(&mut doc, 4..5, "中", "1");
        assert_eq!(anchor(&doc).state.status, expected);
        edit(&mut doc, 4..7, "文", "2");
        assert_eq!(anchor(&doc).state.status, expected);
        let end = doc.text().len();
        edit(&mut doc, 0..end, "", "3");
        assert_eq!(anchor(&doc).state.status, AnchorStatus::Detached);
    }
}

// Kept separate from purpose checks to test that full replacement ambiguity is
// retained even after subsequent internal or boundary edits.
#[test]
fn review_remains_until_explicit_resolution() {
    let mut doc = document("abcde", 1..4, AnchorPurpose::ParagraphAssociation);
    edit(&mut doc, 1..4, "XYZ", "1");
    edit(&mut doc, 2..2, "!", "2");
    assert_eq!(anchor(&doc).state, state(1..5, AnchorStatus::NeedsReview));
    edit(&mut doc, 0..0, ".", "3");
    assert_eq!(anchor(&doc).state, state(2..6, AnchorStatus::NeedsReview));
}

#[test]
fn detached_is_only_a_navigation_tombstone() {
    let mut doc = document("0123456789", 3..7, AnchorPurpose::Annotation);
    edit(&mut doc, 2..8, "", "1");
    assert_eq!(anchor(&doc).state, state(2..2, AnchorStatus::Detached));
    edit(&mut doc, 2..2, "中文", "2");
    assert_eq!(anchor(&doc).state, state(8..8, AnchorStatus::Detached));
    edit(&mut doc, 0..9, "X", "3");
    assert_eq!(anchor(&doc).state, state(0..0, AnchorStatus::Detached));
    assert_eq!(anchor(&doc).quote, "3456");
    assert_eq!(anchor(&doc).prefix, "012");
    assert_eq!(anchor(&doc).suffix, "789");
}

#[test]
fn unicode_roundtrips_at_every_scalar_boundary() {
    for text in [
        "",
        "ASCII\n",
        "中文，标点。",
        "e\u{301}",
        "👨‍👩‍👧‍👦",
        "a😀中\r\n𐐀",
    ] {
        for byte in 0..=text.len() {
            let result = utf8_to_utf16(text, byte);
            if text.is_char_boundary(byte) {
                let units = result.unwrap();
                assert_eq!(utf16_to_utf8(text, units), Ok(byte));
            } else {
                assert_eq!(result, Err(CoreError::InvalidUtf8Boundary));
            }
        }
        for units in 0..=text.encode_utf16().count() {
            if let Ok(byte) = utf16_to_utf8(text, units) {
                assert_eq!(utf8_to_utf16(text, byte), Ok(units));
            } else {
                assert_eq!(
                    utf16_to_utf8(text, units),
                    Err(CoreError::InvalidUtf16Boundary)
                );
            }
        }
        assert_eq!(
            utf16_to_utf8(text, text.encode_utf16().count() + 1),
            Err(CoreError::InvalidRange)
        );
        assert_eq!(
            utf8_to_utf16(text, text.len() + 1),
            Err(CoreError::InvalidRange)
        );
    }
    assert_eq!(utf16_to_utf8("😀", 1), Err(CoreError::InvalidUtf16Boundary));
}

#[test]
fn unicode_anchor_edits_preserve_bytes_and_evidence() {
    for selected in ["中文", "😀", "e\u{301}", "👨‍👩‍👧‍👦"] {
        let original = format!("前{selected}后");
        let mut doc = document(&original, 3..3 + selected.len(), AnchorPurpose::Annotation);
        let evidence = (
            anchor(&doc).quote.clone(),
            anchor(&doc).prefix.clone(),
            anchor(&doc).suffix.clone(),
        );
        edit(&mut doc, 3..3, "😀", "1");
        assert_eq!(&doc.text()[anchor(&doc).state.range_utf8.clone()], selected);
        let end = anchor(&doc).state.range_utf8.end;
        edit(&mut doc, end..end, "e\u{301}", "2");
        assert_eq!(&doc.text()[anchor(&doc).state.range_utf8.clone()], selected);
        let range = anchor(&doc).state.range_utf8.clone();
        edit(&mut doc, range, "替换", "3");
        assert_eq!(anchor(&doc).state.status, AnchorStatus::NeedsReview);
        assert_eq!(
            (
                &anchor(&doc).quote,
                &anchor(&doc).prefix,
                &anchor(&doc).suffix
            ),
            (&evidence.0, &evidence.1, &evidence.2)
        );
        doc.undo(doc.revision()).unwrap();
        assert_eq!(&doc.text()[anchor(&doc).state.range_utf8.clone()], selected);
        doc.redo(doc.revision()).unwrap();
        assert_eq!(&doc.text()[anchor(&doc).state.range_utf8.clone()], "替换");
    }
}

#[test]
#[allow(clippy::reversed_empty_ranges)] // invalid fixtures are the point of this test
fn rejected_transactions_preserve_entire_document_and_history() {
    let mut doc = document("a中😀z", 1..8, AnchorPurpose::Annotation);
    edit(&mut doc, 0..0, "!", "first");
    doc.undo(doc.revision()).unwrap();
    let baseline = doc.clone();
    let valid = TextEdit {
        document_id: "doc".into(),
        base_revision: doc.revision(),
        range_utf8: 1..4,
        inserted: "文".into(),
        origin: EditOrigin::Paste,
        undo_group: "x".into(),
    };
    let invalid = [
        TextEdit {
            document_id: "other".into(),
            ..valid.clone()
        },
        TextEdit {
            base_revision: 0,
            ..valid.clone()
        },
        TextEdit {
            range_utf8: 5..4,
            ..valid.clone()
        },
        TextEdit {
            range_utf8: 0..100,
            ..valid.clone()
        },
        TextEdit {
            range_utf8: 2..4,
            ..valid.clone()
        },
        TextEdit {
            range_utf8: 4..6,
            ..valid.clone()
        },
    ];
    for operation in invalid {
        assert!(doc.apply_edit(operation).is_err());
        assert_eq!(doc, baseline);
    }
    assert_eq!(
        TextEdit::from_utf8(
            "doc".into(),
            doc.revision(),
            0..0,
            &[0xff],
            EditOrigin::Paste,
            "x".into()
        ),
        Err(CoreError::InvalidUtf8)
    );
    assert_eq!(doc, baseline);
    assert!(doc.undo(0).is_err());
    assert!(doc.redo(0).is_err());
    assert_eq!(doc, baseline);
    doc.redo(doc.revision()).unwrap();
    assert_eq!(doc.text(), "!a中😀z");
}

#[test]
fn anchor_creation_is_validated_without_mutation() {
    let mut doc = Document::new("doc".into(), "a中b".into());
    for (rev, range, context) in [
        (1, 1..4, 0..5),
        (0, 1..1, 0..5),
        (0, 2..4, 0..5),
        (0, 1..4, 2..5),
        (0, 1..4, 0..3),
        (0, 1..6, 0..6),
    ] {
        let before = doc.clone();
        assert!(
            doc.add_anchor("x".into(), rev, AnchorPurpose::Annotation, range, context)
                .is_err()
        );
        assert_eq!(doc, before);
    }
    doc.add_anchor("x".into(), 0, AnchorPurpose::Annotation, 1..4, 0..5)
        .unwrap();
    doc.remove_anchor(&"x".into());
    assert_eq!(
        doc.add_anchor("x".into(), 0, AnchorPurpose::Annotation, 1..4, 0..5),
        Err(CoreError::AnchorIdAlreadyUsed)
    );
}

#[test]
fn grouped_history_restores_states_not_annotation_content_or_deleted_ids() {
    let mut doc = document("0123456789", 2..6, AnchorPurpose::Annotation);
    doc.add_anchor("deleted".into(), 0, AnchorPurpose::EntityName, 3..5, 0..10)
        .unwrap();
    let original = anchor(&doc).state.clone();
    edit(&mut doc, 2..6, "", "group");
    edit(&mut doc, 2..2, "中文", "group");
    let final_state = anchor(&doc).state.clone();
    doc.remove_anchor(&"deleted".into());
    // Bodies are owned outside the core and remain independent of text history.
    let mut annotation_bodies = BTreeMap::from([("anchor", "old body".to_owned())]);
    annotation_bodies.insert("anchor", "edited later".to_owned());
    assert_eq!(doc.undo(doc.revision()).unwrap(), Some("group".into()));
    assert_eq!(doc.text(), "0123456789");
    assert_eq!(anchor(&doc).state, original);
    assert_eq!(doc.revision(), 3);
    assert!(doc.anchor(&"deleted".into()).is_none());
    assert_eq!(annotation_bodies["anchor"], "edited later");
    doc.redo(doc.revision()).unwrap();
    assert_eq!(doc.text(), "01中文6789");
    assert_eq!(anchor(&doc).state, final_state);
    assert_eq!(anchor(&doc).revision, doc.revision());
    assert!(doc.anchor(&"deleted".into()).is_none());
}

#[test]
fn anchors_created_after_edit_are_mapped_during_history() {
    let mut doc = Document::new("doc".into(), "abcd".into());
    edit(&mut doc, 0..0, "😀", "1");
    doc.add_anchor("later".into(), 1, AnchorPurpose::Annotation, 5..7, 0..8)
        .unwrap();
    doc.undo(1).unwrap();
    assert_eq!(
        doc.anchor(&"later".into()).unwrap().state,
        state(1..3, AnchorStatus::Attached)
    );
    doc.redo(2).unwrap();
    assert_eq!(
        doc.anchor(&"later".into()).unwrap().state,
        state(5..7, AnchorStatus::Attached)
    );
}

#[test]
fn history_branching_and_empty_stack() {
    let mut doc = document("abcd", 1..3, AnchorPurpose::Annotation);
    assert_eq!(doc.undo(0), Ok(None));
    assert_eq!(doc.revision(), 0);
    edit(&mut doc, 1..2, "X", "1");
    edit(&mut doc, 2..3, "Y", "2");
    doc.undo(2).unwrap();
    assert_eq!(doc.text(), "aXcd");
    edit(&mut doc, 2..3, "Z", "3");
    assert_eq!(doc.redo(4), Ok(None));
    assert_eq!(doc.text(), "aXZd");
    doc.undo(4).unwrap();
    doc.undo(5).unwrap();
    assert_eq!(doc.text(), "abcd");
    assert_eq!(anchor(&doc).state, state(1..3, AnchorStatus::Attached));
}

#[test]
fn revision_exhaustion_is_atomic() {
    let mut doc = document("abc", 0..2, AnchorPurpose::Annotation);
    doc.revision = u64::MAX;
    let before = doc.clone();
    let operation = TextEdit {
        document_id: "doc".into(),
        base_revision: u64::MAX,
        range_utf8: 0..0,
        inserted: "x".into(),
        origin: EditOrigin::Input,
        undo_group: "1".into(),
    };
    assert_eq!(doc.apply_edit(operation), Err(CoreError::RevisionOverflow));
    assert_eq!(doc.undo(u64::MAX), Err(CoreError::RevisionOverflow));
    assert_eq!(doc, before);
}

#[test]
fn exhaustive_small_unicode_ranges_stay_valid_and_undo_exactly() {
    let original = "a中😀e\u{301}z";
    let boundaries: Vec<_> = original
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(original.len()))
        .collect();
    for (si, &s) in boundaries.iter().enumerate() {
        for &e in &boundaries[si + 1..] {
            for (ai, &a) in boundaries.iter().enumerate() {
                for &b in &boundaries[ai..] {
                    for inserted in ["", "X", "中文", "👨‍👩‍👧‍👦"] {
                        let mut doc = document(original, s..e, AnchorPurpose::Annotation);
                        let original_state = anchor(&doc).state.clone();
                        edit(&mut doc, a..b, inserted, "test");
                        let result_state = anchor(&doc).state.clone();
                        validate_range(doc.text(), &result_state.range_utf8).unwrap();
                        if result_state.status == AnchorStatus::Detached {
                            assert!(result_state.range_utf8.is_empty());
                        } else {
                            assert!(!result_state.range_utf8.is_empty());
                        }
                        let result_text = doc.text().to_owned();
                        doc.undo(1).unwrap();
                        assert_eq!(doc.text(), original);
                        assert_eq!(anchor(&doc).state, original_state);
                        doc.redo(2).unwrap();
                        assert_eq!(doc.text(), result_text);
                        assert_eq!(anchor(&doc).state, result_state);
                    }
                }
            }
        }
    }
}

fn chinese_100k_fixture() -> String {
    "春江花月夜".repeat(20_000)
}

#[test]
fn hundred_thousand_character_fixture() {
    let text = chinese_100k_fixture();
    assert_eq!(text.chars().count(), 100_000);
    let mut doc = document(&text, 149_997..150_012, AnchorPurpose::Annotation);
    let quote = anchor(&doc).quote.clone();
    edit(&mut doc, 150_000..150_003, "😀", "1");
    assert_eq!(doc.text().len(), 300_001);
    assert_eq!(
        anchor(&doc).state,
        state(149_997..150_013, AnchorStatus::Modified)
    );
    doc.undo(1).unwrap();
    assert_eq!(doc.text(), text);
    assert_eq!(anchor(&doc).quote, quote);
}

#[test]
fn rebind_recaptures_evidence_and_reattaches_a_detached_anchor() {
    let mut doc = document("春天来了，林舟出门。", 15..21, AnchorPurpose::Annotation);
    let id = anchor(&doc).id.clone();
    // Delete the whole annotated phrase: the anchor detaches (zero-width).
    edit(&mut doc, 15..21, "", "delete");
    assert_eq!(anchor(&doc).state.status, AnchorStatus::Detached);
    // Rebind to a different phrase in the current text: same identity, new
    // evidence, Attached. / 重新绑定到当前正文的另一短语：身份保留、证据重采。
    doc.rebind_anchor(&id, 15..24, 12..24).unwrap();
    let rebound = anchor(&doc);
    assert_eq!(rebound.id, id, "identity survives a rebind");
    assert_eq!(rebound.quote, "出门。");
    assert_eq!(rebound.state, state(15..24, AnchorStatus::Attached));
    assert_eq!(rebound.prefix, "，");
    assert_eq!(rebound.suffix, "");

    assert!(matches!(
        doc.rebind_anchor(&AnchorId("missing".into()), 0..3, 0..3),
        Err(CoreError::UnknownAnchor)
    ));
    assert!(matches!(
        doc.rebind_anchor(&id, 6..6, 6..6),
        Err(CoreError::EmptyAnchor)
    ));
}

// Regression guard for undo-after-rebind: every Attached anchor must still
// quote exactly the text under its range after any history step, or the
// store's quote-mismatch gate would reject every save of the document.
// / 回归保护：每步历史操作后 Attached 锚点引文必须与其范围下的正文一致，
// 否则存储端校验会拒绝该文档的所有后续保存。
fn assert_saveable(doc: &Document) {
    for anchor in doc.anchors() {
        if anchor.state.status == AnchorStatus::Attached {
            assert_eq!(
                &doc.text()[anchor.state.range_utf8.clone()],
                anchor.quote.as_str(),
                "anchor {} must quote its exact current range",
                anchor.id.0
            );
        }
    }
}

#[test]
fn undo_after_rebind_keeps_rebound_quote() {
    let mut doc = document("abcdef", 0..3, AnchorPurpose::Annotation);
    // The edit overlaps the anchor's tail: "abcdef" -> "abXYef", 0..3 -> 0..4.
    edit(&mut doc, 2..4, "XY", "1");
    assert_eq!(doc.text(), "abXYef");
    let id = anchor(&doc).id.clone();
    // Rebind elsewhere: new evidence "ef", new generation.
    // / 重绑到别处：新证据、新绑定代数。
    doc.rebind_anchor(&id, 4..6, 0..6).unwrap();
    assert_eq!(anchor(&doc).quote, "ef");
    doc.undo(doc.revision()).unwrap();
    assert_eq!(doc.text(), "abcdef");
    // The recorded pre-edit state (0..3) must not override the rebound binding.
    let rebound = anchor(&doc);
    assert_eq!(rebound.state, state(4..6, AnchorStatus::Attached));
    assert_eq!(rebound.quote, "ef");
    assert_eq!(&doc.text()[rebound.state.range_utf8.clone()], rebound.quote);
    doc.redo(doc.revision()).unwrap();
    assert_eq!(doc.text(), "abXYef");
    let rebound = anchor(&doc);
    assert_eq!(rebound.state, state(4..6, AnchorStatus::Attached));
    assert_eq!(&doc.text()[rebound.state.range_utf8.clone()], rebound.quote);
}

#[test]
fn normal_anchor_still_restores_recorded_state() {
    let mut doc = document("abcdefgh", 1..4, AnchorPurpose::Annotation);
    doc.add_anchor("other".into(), 0, AnchorPurpose::Annotation, 5..8, 0..8)
        .unwrap();
    let other: AnchorId = "other".into();
    // "abcdefgh" -> "abQh": anchor 1..4 -> 1..3 Modified, other 5..8 -> 2..4
    // Modified; both changes are recorded at generation 0.
    let record = edit(&mut doc, 2..7, "Q", "1");
    assert_eq!(doc.text(), "abQh");
    let anchor_change = record
        .anchors
        .iter()
        .find(|change| change.id == "anchor".into())
        .unwrap();
    let other_change = record
        .anchors
        .iter()
        .find(|change| change.id == other)
        .unwrap();
    assert_eq!(anchor_change.generation, 0);
    assert_eq!(other_change.generation, 0);
    // Rebind only the first anchor; the other keeps its original generation.
    doc.rebind_anchor(&"anchor".into(), 3..4, 0..4).unwrap();
    doc.undo(doc.revision()).unwrap();
    assert_eq!(doc.text(), "abcdefgh");
    // The non-rebound anchor is restored to its recorded pre-edit state.
    let restored = doc.anchor(&other).unwrap();
    assert_eq!(restored.state, other_change.before);
    assert_eq!(restored.state, state(5..8, AnchorStatus::Attached));
    // The rebound anchor keeps its rebound binding via positional mapping.
    let rebound = anchor(&doc);
    assert_eq!(rebound.state, state(7..8, AnchorStatus::Attached));
    assert_eq!(&doc.text()[rebound.state.range_utf8.clone()], rebound.quote);
    doc.redo(doc.revision()).unwrap();
    assert_eq!(doc.text(), "abQh");
    let replayed = doc.anchor(&other).unwrap();
    assert_eq!(replayed.state, other_change.after);
    assert_eq!(replayed.state, state(2..4, AnchorStatus::Modified));
    let rebound = anchor(&doc);
    assert_eq!(rebound.state, state(3..4, AnchorStatus::Attached));
    assert_eq!(&doc.text()[rebound.state.range_utf8.clone()], rebound.quote);
}

#[test]
fn multiple_rebinds_and_sequences() {
    let mut doc = document("abcdefghij", 1..4, AnchorPurpose::Annotation);
    let a = anchor(&doc).id.clone();
    doc.add_anchor("other".into(), 0, AnchorPurpose::Annotation, 6..9, 0..10)
        .unwrap();
    let b: AnchorId = "other".into();
    // g1: "abcdefghij" -> "abcdXghij"; a keeps 1..4, b shifts 6..9 -> 5..8.
    edit(&mut doc, 4..6, "X", "g1");
    assert_eq!(doc.text(), "abcdXghij");
    assert_saveable(&doc);
    // Rebind a (generation 0 -> 1) to "j".
    doc.rebind_anchor(&a, 8..9, 0..9).unwrap();
    assert_saveable(&doc);
    // g2: "abcdXghij" -> "wXYbcdXghij"; a 8..9 -> 10..11, b 5..8 -> 7..10.
    edit(&mut doc, 0..1, "wXY", "g2");
    assert_eq!(doc.text(), "wXYbcdXghij");
    assert_saveable(&doc);
    // Rebind b (generation 0 -> 1) to "cd".
    doc.rebind_anchor(&b, 4..6, 0..6).unwrap();
    assert_saveable(&doc);
    // g3: "wXYbcdXghij" -> "wXYbcdXghiee"; a 10..11 -> 10..12 NeedsReview.
    edit(&mut doc, 10..11, "ee", "g3");
    assert_eq!(doc.text(), "wXYbcdXghiee");
    assert_saveable(&doc);
    // Rebind b again (generation 1 -> 2): two rebinds of the same anchor.
    // / 再次重绑 b：同一锚点第二次重绑。
    doc.rebind_anchor(&b, 6..7, 0..7).unwrap();
    assert_saveable(&doc);

    // Phase 1: undo x3 then redo x2.
    doc.undo(doc.revision()).unwrap(); // g3 reversed -> "wXYbcdXghij"
    assert_eq!(doc.text(), "wXYbcdXghij");
    assert_eq!(anchor(&doc).state, state(10..11, AnchorStatus::Attached));
    assert_eq!(
        doc.anchor(&b).unwrap().state,
        state(6..7, AnchorStatus::Attached)
    );
    assert_saveable(&doc);
    doc.undo(doc.revision()).unwrap(); // g2 reversed -> "abcdXghij"
    assert_eq!(doc.text(), "abcdXghij");
    assert_eq!(anchor(&doc).state, state(8..9, AnchorStatus::Attached));
    // b was rebound after g2: positional mapping, not its recorded state.
    assert_eq!(
        doc.anchor(&b).unwrap().state,
        state(4..5, AnchorStatus::Attached)
    );
    assert_saveable(&doc);
    doc.undo(doc.revision()).unwrap(); // g1 reversed -> "abcdefghij"
    assert_eq!(doc.text(), "abcdefghij");
    assert_eq!(anchor(&doc).state, state(9..10, AnchorStatus::Attached));
    // g1 full-covers b's current range; its stale record must not restore 6..9.
    assert!(matches!(
        doc.anchor(&b).unwrap().state.status,
        AnchorStatus::NeedsReview
    ));
    assert_saveable(&doc);
    doc.redo(doc.revision()).unwrap(); // g1 forward -> "abcdXghij"
    assert_eq!(doc.text(), "abcdXghij");
    assert_eq!(anchor(&doc).state, state(8..9, AnchorStatus::Attached));
    assert_saveable(&doc);
    doc.redo(doc.revision()).unwrap(); // g2 forward -> "wXYbcdXghij"
    assert_eq!(doc.text(), "wXYbcdXghij");
    assert_eq!(anchor(&doc).state, state(10..11, AnchorStatus::Attached));
    // b stays NeedsReview from the g1 round-trip; mapping never re-attaches.
    // / b 保持待审状态；位置映射不会自动重新附着。
    assert_eq!(
        doc.anchor(&b).unwrap().state,
        state(6..7, AnchorStatus::NeedsReview)
    );
    assert_saveable(&doc);

    // Phase 2: interleaved order — undo, redo, undo, undo, redo.
    doc.undo(doc.revision()).unwrap();
    assert_eq!(doc.text(), "abcdXghij");
    assert_eq!(anchor(&doc).state, state(8..9, AnchorStatus::Attached));
    assert_eq!(
        doc.anchor(&b).unwrap().state,
        state(4..5, AnchorStatus::NeedsReview)
    );
    assert_saveable(&doc);
    doc.redo(doc.revision()).unwrap();
    assert_eq!(doc.text(), "wXYbcdXghij");
    assert_eq!(anchor(&doc).state, state(10..11, AnchorStatus::Attached));
    assert_eq!(
        doc.anchor(&b).unwrap().state,
        state(6..7, AnchorStatus::NeedsReview)
    );
    assert_saveable(&doc);
    doc.undo(doc.revision()).unwrap();
    assert_eq!(doc.text(), "abcdXghij");
    assert_eq!(anchor(&doc).state, state(8..9, AnchorStatus::Attached));
    assert_saveable(&doc);
    doc.undo(doc.revision()).unwrap();
    assert_eq!(doc.text(), "abcdefghij");
    assert_eq!(anchor(&doc).state, state(9..10, AnchorStatus::Attached));
    assert_saveable(&doc);
    doc.redo(doc.revision()).unwrap();
    assert_eq!(doc.text(), "abcdXghij");
    assert_eq!(anchor(&doc).state, state(8..9, AnchorStatus::Attached));
    assert_saveable(&doc);
}
