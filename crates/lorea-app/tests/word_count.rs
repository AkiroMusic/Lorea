//! Word count rule (task item 8 / plan §3.3): non-whitespace character count,
//! never a byte length. Covers Chinese, emoji (multi-byte, multi-codepoint
//! sequences), CRLF line endings and whitespace-only text.
//!
//! / 字数口径：非空白字符数，非字节长度。覆盖中文、emoji、CRLF 与纯空白文本。

use lorea_app::status_bar::word_count;

/// Plain ASCII counts every non-space character.
/// / 普通 ASCII 按非空白字符计数。
#[test]
fn ascii_words_and_spaces() {
    assert_eq!(word_count(""), 0);
    assert_eq!(word_count("hello"), 5);
    assert_eq!(word_count("hello world"), 10, "the space is not counted");
    assert_eq!(word_count("   "), 0, "whitespace-only text counts zero");
}

/// CRLF line endings are whitespace and never counted.
/// / CRLF 属于空白，不计入。
#[test]
fn crlf_line_endings_are_not_counted() {
    assert_eq!(word_count("a\r\nb\r\n"), 2, "CR and LF are whitespace");
    assert_eq!(
        word_count("第一行\r\n第二行\r\n"),
        6,
        "Chinese chars counted, CRLF not"
    );
}

/// Chinese text: one codepoint per character, not UTF-8 byte length.
/// / 中文：按码点计数，而非 UTF-8 字节长度。
#[test]
fn chinese_counts_codepoints_not_bytes() {
    // 三个汉字 = 9 UTF-8 字节，但字数必须是 3。
    assert_eq!(word_count("小说写作"), 4);
    assert_ne!(
        word_count("小说写作"),
        "小说写作".len(),
        "never the byte length"
    );
}

/// Emoji: multi-byte sequences count per Unicode scalar value.
/// / emoji：按 Unicode 标量计数。
#[test]
fn emoji_counts_scalars() {
    assert_eq!(word_count("🦀"), 1, "one crab = one scalar (4 bytes)");
    assert_eq!(word_count("写🦀作"), 3, "Chinese + emoji mix");
    assert_eq!(word_count("🦀🦀🦀"), 3);
    assert_ne!(word_count("🦀🦀🦀"), "🦀🦀🦀".len(), "never bytes");
}

/// The status bar and the adapter share one counting rule.
/// / 状态栏与适配器共用同一口径。
#[test]
fn rule_matches_editor_adapter_reexport() {
    let text = "第一行\r\n第二行 🦀\r\n";
    assert_eq!(
        word_count(text),
        lorea_app::editor_adapter::word_count(text),
        "status bar and adapter share one rule"
    );
}
