use super::*;

#[test]
fn txt_decodes_utf8_and_gbk_with_warnings() {
    let limits = ImportLimits::default();
    let utf8 = extract_bytes(
        "第一章\n\n这是正文。".as_bytes(),
        ImportFormat::Txt,
        "示例",
        &limits,
    )
    .unwrap();
    assert_eq!(utf8.blocks.len(), 2);
    assert_eq!(utf8.blocks[0].text, "第一章");
    assert_eq!(utf8.encoding.as_deref(), Some("UTF-8"));

    let (gbk, _, had_errors) = encoding_rs::GBK.encode("中文正文\n\n第二段");
    assert!(!had_errors);
    let decoded = extract_bytes(&gbk, ImportFormat::Txt, "GBK 素材", &limits).unwrap();
    assert!(
        decoded
            .blocks
            .iter()
            .any(|block| block.text.contains("中文正文")),
        "{decoded:?}"
    );
    assert!(
        decoded
            .warnings
            .iter()
            .any(|warning| warning.to_lowercase().contains("gb")),
        "encoding warning is explicit: {decoded:?}"
    );

    let empty = extract_bytes(b"   \n\n  ", ImportFormat::Txt, "空", &limits).unwrap_err();
    assert!(empty.to_string().contains("没有可用文本"));
}

#[test]
fn txt_splits_single_newlines_and_keeps_full_width_indent() {
    let limits = ImportLimits::default();
    // Webnovel TXT separates paragraphs with bare newlines; the ideographic
    // indent must survive, and an indent-only line still counts as blank.
    // / 网文 TXT 以裸换行分段；全角缩进须保留，仅含全角空格的行仍视为空白。
    let document = extract_bytes(
        "第一章\n这是正文。\n　　缩进段。\n\n空行后的段落".as_bytes(),
        ImportFormat::Txt,
        "单换行",
        &limits,
    )
    .unwrap();
    let texts: Vec<&str> = document
        .blocks
        .iter()
        .map(|block| block.text.as_str())
        .collect();
    assert_eq!(
        texts,
        vec!["第一章", "这是正文。", "　　缩进段。", "空行后的段落"]
    );
    assert_eq!(document.blocks[3].locator, "char:18");

    let indent_only = extract_bytes(
        "第一段\n　　\n第二段。".as_bytes(),
        ImportFormat::Txt,
        "缩进行",
        &limits,
    )
    .unwrap();
    assert_eq!(indent_only.blocks.len(), 2);
    assert!(
        indent_only.blocks.iter().all(|block| block.text != "　　"),
        "indent-only line stays blank: {indent_only:?}"
    );
}

#[test]
fn oversized_paragraph_chunks_at_running_offsets() {
    let limits = ImportLimits::default();
    let long = "字".repeat(9_000);
    let document = extract_bytes(long.as_bytes(), ImportFormat::Txt, "长文", &limits).unwrap();
    assert_eq!(document.blocks.len(), 3);
    assert_eq!(document.blocks[0].locator, "char:0");
    assert_eq!(document.blocks[1].locator, "char:4000");
    assert_eq!(document.blocks[2].locator, "char:8000");
    assert_eq!(document.blocks[0].text.chars().count(), 4_000);
    assert_eq!(document.blocks[2].text.chars().count(), 1_000);
    let joined: String = document
        .blocks
        .iter()
        .map(|block| block.text.as_str())
        .collect();
    assert_eq!(joined, long);
}

#[test]
fn block_limit_error_explains_the_combination() {
    // 平均段落不足 200 字时，块数上限会先于字符上限触发；报错须同时给出两个限额。
    // / With short paragraphs the block limit binds before the character
    // limit; the error must name both numbers.
    let limits = ImportLimits {
        max_blocks: 2,
        max_chars: 100,
        ..ImportLimits::default()
    };
    let error = extract_bytes(
        "一\n二\n三\n四".as_bytes(),
        ImportFormat::Txt,
        "超限",
        &limits,
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("too many source blocks"),
        "{error}"
    );
    assert!(
        error.to_string().contains("100"),
        "character limit named in the message: {error}"
    );
}

#[test]
fn undecodable_txt_reports_uncertain_encoding() {
    let limits = ImportLimits::default();
    // 0xFF is invalid in UTF-8, GB18030 and GBK alike, so decoding must reach
    // the honest "uncertain encoding" fallback instead of a fake GBK label.
    // / 0xFF 在 UTF-8、GB18030 与 GBK 下均非法，解码须到达如实的
    // “编码无法可靠识别”兜底，而非伪造的 GBK 标签。
    let binary = [0xFF_u8, 0xFF, b' ', b't', b'e', b's', b't'];
    let decoded = extract_bytes(&binary, ImportFormat::Txt, "二进制", &limits).unwrap();
    assert_eq!(
        decoded.encoding, None,
        "uncertain encoding is not faked: {decoded:?}"
    );
    assert!(
        decoded
            .warnings
            .iter()
            .any(|warning| warning.contains("编码无法可靠识别")),
        "{decoded:?}"
    );
    assert!(
        decoded
            .blocks
            .iter()
            .any(|block| block.text.contains("test")),
        "{decoded:?}"
    );
}

#[test]
fn docx_extracts_body_text_and_title() {
    use std::io::Write as _;

    // Minimal WordprocessingML package: three body paragraphs (one with an
    // ideographic indent), a tab and a line break, plus a core title. Styles
    // and images are intentionally absent; the extractor must still produce
    // stable paragraph locators.
    // / 最小 WordprocessingML 包：三个正文段落（其一含全角缩进）、制表与换行、
    // 核心标题；不包含样式与图片，提取器仍须产出稳定段落定位。
    let document_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>第一段</w:t></w:r></w:p>
    <w:p><w:r><w:t>第二</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>段</w:t></w:r><w:r><w:br/></w:r><w:r><w:t>换行</w:t></w:r></w:p>
    <w:p><w:r><w:t>　　第三段</w:t></w:r></w:p>
    <w:p></w:p>
    <w:tbl><w:tr><w:tc><w:p><w:r><w:t>表格</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
  </w:body>
</w:document>"#;
    let core_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:title>Word 素材</dc:title>
</cp:coreProperties>"#;

    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut buffer);
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file("word/document.xml", options).unwrap();
        writer.write_all(document_xml.as_bytes()).unwrap();
        writer.start_file("docProps/core.xml", options).unwrap();
        writer.write_all(core_xml.as_bytes()).unwrap();
        writer.finish().unwrap();
    }

    let document = extract_bytes(
        buffer.get_ref(),
        ImportFormat::Docx,
        "fallback",
        &ImportLimits::default(),
    )
    .expect("docx extraction");
    assert_eq!(document.title, "Word 素材");
    assert_eq!(document.encoding.as_deref(), Some("UTF-8"));
    assert_eq!(document.blocks[0].text, "第一段");
    assert_eq!(document.blocks[0].locator, "docx:p:1");
    assert_eq!(
        document.blocks[1].text,
        "第二	段
换行"
    );
    assert_eq!(document.blocks[1].locator, "docx:p:2");
    assert_eq!(document.blocks[2].text, "　　第三段");
    assert_eq!(document.blocks[2].locator, "docx:p:3");
    assert!(
        document.blocks.iter().any(|block| block.text == "表格"),
        "table cell paragraphs are included: {:?}",
        document.blocks
    );
    assert!(
        document
            .warnings
            .iter()
            .any(|warning| warning.contains("DOCX")),
        "the text-only limit is stated: {:?}",
        document.warnings
    );

    let empty = extract_bytes(
        b"not a zip",
        ImportFormat::Docx,
        "bad",
        &ImportLimits::default(),
    )
    .unwrap_err();
    assert!(empty.to_string().contains("DOCX ZIP"), "{empty}");
}

#[test]
fn html_strips_scripts_and_preserves_paragraphs() {
    let html = "<html><head><title>标题</title><script>alert(1)</script></head>\
                <body><h1>第一章</h1><p>第一段。</p><p>第二段。</p>\
                <style>.x{}</style><div>第三段</div></body></html>";
    let document = extract_html_str(html, "hint", &ImportLimits::default()).unwrap();
    assert_eq!(document.title, "标题");
    let text = document
        .blocks
        .iter()
        .map(|block| block.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("第一章"));
    assert!(text.contains("第三段"));
    assert!(!text.contains("alert"), "script content removed: {text}");
    assert!(!text.contains(".x"), "style content removed: {text}");
}

#[test]
fn html_keeps_soft_breaks_and_full_width_indent() {
    // A single <br> is a soft break kept inside the paragraph (like DOCX
    // w:br); a doubled <br> still reads as a paragraph edge, and ideographic
    // indents are preserved. / 单个 <br> 是与 DOCX w:br 一致的段内软换行；连续两个
    // <br> 仍为段界，全角缩进保留。
    let document = extract_html_str(
        "<html><body><p>line1<br>line2</p><p>　　缩进段。</p><p>a<br><br>b</p></body></html>",
        "hint",
        &ImportLimits::default(),
    )
    .unwrap();
    let texts: Vec<&str> = document
        .blocks
        .iter()
        .map(|block| block.text.as_str())
        .collect();
    assert_eq!(texts, vec!["line1\nline2", "　　缩进段。", "a", "b"]);
    assert_eq!(document.blocks[1].locator, "html:13");
}

#[test]
fn html_detects_gbk_and_bom_encodings() {
    let limits = ImportLimits::default();

    // A GBK page declaring its charset decodes with it and the label is
    // honest, instead of html5ever's lossy UTF-8 garbage.
    // / 声明了编码的 GBK 页面按声明解码并如实标注，而非 html5ever 的有损 UTF-8 乱码。
    let (gbk, _, had_errors) = encoding_rs::GBK
        .encode("<html><head><meta charset=\"gbk\"></head><body><p>中文正文</p></body></html>");
    assert!(!had_errors);
    let declared = extract_bytes(&gbk, ImportFormat::Html, "GBK 页面", &limits).unwrap();
    assert_eq!(declared.encoding.as_deref(), Some("GBK"));
    assert!(
        declared
            .blocks
            .iter()
            .any(|block| block.text.contains("中文正文")),
        "{declared:?}"
    );

    // Without a declaration the TXT sniffing chain still recovers GBK text.
    // / 无声明时退回与 TXT 相同的探测链，仍能还原 GBK 文本。
    let (gbk_plain, _, _) = encoding_rs::GBK.encode("<html><body><p>第二段正文</p></body></html>");
    let fallback = extract_bytes(&gbk_plain, ImportFormat::Html, "页面", &limits).unwrap();
    assert!(
        fallback
            .encoding
            .as_deref()
            .is_some_and(|name| name.to_lowercase().starts_with("gb")),
        "{fallback:?}"
    );
    assert!(
        fallback
            .blocks
            .iter()
            .any(|block| block.text.contains("第二段正文")),
        "{fallback:?}"
    );

    // A UTF-8 BOM outranks every sniffing. / UTF-8 BOM 优先于一切探测。
    let mut bom = vec![0xEF, 0xBB, 0xBF];
    bom.extend_from_slice("<html><body><p>BOM 正文</p></body></html>".as_bytes());
    let with_bom = extract_bytes(&bom, ImportFormat::Html, "页面", &limits).unwrap();
    assert_eq!(with_bom.encoding.as_deref(), Some("UTF-8 BOM"));
    assert!(
        with_bom
            .blocks
            .iter()
            .any(|block| block.text.contains("BOM 正文")),
        "{with_bom:?}"
    );
}

#[test]
fn epub_follows_spine_order_and_reads_titles() {
    use std::io::Write as _;

    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut buffer);
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file("mimetype", options).unwrap();
        writer.write_all(b"application/epub+zip").unwrap();
        writer
            .start_file("META-INF/container.xml", options)
            .unwrap();
        writer
            .write_all(
                br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#,
            )
            .unwrap();
        writer.start_file("OEBPS/content.opf", options).unwrap();
        writer
            .write_all(
                r#"<?xml version="1.0"?><package xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>书名</dc:title></metadata><manifest><item id="a" href="b.xhtml" media-type="application/xhtml+xml"/><item id="b" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#
                    .as_bytes(),
            )
            .unwrap();
        writer.start_file("OEBPS/b.xhtml", options).unwrap();
        writer
            .write_all(b"<html><body><p>SECOND</p></body></html>")
            .unwrap();
        writer.start_file("OEBPS/a.xhtml", options).unwrap();
        writer
            .write_all(b"<html><body><p>FIRST</p></body></html>")
            .unwrap();
        writer.finish().unwrap();
    }
    let bytes = buffer.into_inner();
    let document = extract_bytes(
        &bytes,
        ImportFormat::Epub,
        "fallback",
        &ImportLimits::default(),
    )
    .unwrap();
    assert_eq!(document.title, "书名");
    let text = document
        .blocks
        .iter()
        .map(|block| block.text.as_str())
        .collect::<Vec<_>>()
        .join("|");
    assert!(
        text.find("SECOND").unwrap() < text.find("FIRST").unwrap(),
        "spine order wins over zip order: {text}"
    );
    assert!(document.blocks[0].locator.starts_with("epub:1:"));
}

#[test]
fn epub_decodes_percent_encoded_spine_hrefs() {
    use std::io::Write as _;

    // OPF hrefs are URIs, so a file name with a space is written as
    // `chapter%201.xhtml` while the zip entry keeps the raw name; the chapter
    // must not be silently dropped.
    // / OPF href 是 URI，含空格的文件名写作 chapter%201.xhtml，而 zip 条目保留
    // 原始名；该章不得被静默丢弃。
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut buffer);
        let options = zip::write::SimpleFileOptions::default();
        writer
            .start_file("META-INF/container.xml", options)
            .unwrap();
        writer
            .write_all(
                br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#,
            )
            .unwrap();
        writer.start_file("OEBPS/content.opf", options).unwrap();
        writer
            .write_all(
                r#"<?xml version="1.0"?><package><manifest><item id="a" href="chapter%201.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#
                    .as_bytes(),
            )
            .unwrap();
        writer.start_file("OEBPS/chapter 1.xhtml", options).unwrap();
        writer
            .write_all(b"<html><body><p>FIRST</p></body></html>")
            .unwrap();
        writer.finish().unwrap();
    }
    let bytes = buffer.into_inner();
    let document = extract_bytes(
        &bytes,
        ImportFormat::Epub,
        "fallback",
        &ImportLimits::default(),
    )
    .unwrap();
    let text = document
        .blocks
        .iter()
        .map(|block| block.text.as_str())
        .collect::<Vec<_>>()
        .join("|");
    assert!(text.contains("FIRST"), "encoded href resolved: {text}");
    assert!(
        document.blocks[0].locator.contains("chapter 1.xhtml"),
        "locator uses the decoded entry name: {:?}",
        document.blocks[0].locator
    );
    assert!(
        !document
            .warnings
            .iter()
            .any(|warning| warning.contains("missing spine item")),
        "no chapter is dropped: {:?}",
        document.warnings
    );
}

#[test]
fn epub_reports_chapter_structure_warnings() {
    use std::io::Write as _;

    // A stray </div> is a tree-builder parse error recorded in dom.errors;
    // extract_epub must surface it per chapter, like extract_html does.
    // / 游离的 </div> 是树构建解析错误，会记录进 dom.errors；extract_epub 须
    // 与 extract_html 一样逐章上报。
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut buffer);
        let options = zip::write::SimpleFileOptions::default();
        writer
            .start_file("META-INF/container.xml", options)
            .unwrap();
        writer
            .write_all(
                br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#,
            )
            .unwrap();
        writer.start_file("OEBPS/content.opf", options).unwrap();
        writer
            .write_all(
                r#"<?xml version="1.0"?><package><manifest><item id="a" href="broken.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#
                    .as_bytes(),
            )
            .unwrap();
        writer.start_file("OEBPS/broken.xhtml", options).unwrap();
        writer
            .write_all(b"<html><body></div><p>TEXT</p></body></html>")
            .unwrap();
        writer.finish().unwrap();
    }
    let bytes = buffer.into_inner();
    let document = extract_bytes(
        &bytes,
        ImportFormat::Epub,
        "fallback",
        &ImportLimits::default(),
    )
    .unwrap();
    assert!(
        document
            .blocks
            .iter()
            .any(|block| block.text.contains("TEXT")),
        "{document:?}"
    );
    assert!(
        document
            .warnings
            .iter()
            .any(|warning| warning.contains("结构警告")),
        "structure warning surfaced: {:?}",
        document.warnings
    );
}

#[test]
fn invalid_pdf_reports_a_clear_error() {
    let error = extract_bytes(
        b"this is not a pdf",
        ImportFormat::Pdf,
        "坏文件",
        &ImportLimits::default(),
    )
    .expect_err("invalid PDF refused");
    assert!(!error.to_string().is_empty());
}

#[test]
fn text_layer_pdf_extracts_pages_with_locators() {
    use lopdf::{Document, Object, Stream, dictionary};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! { "F1" => font_id },
    });
    let content = lopdf::content::Content {
        operations: vec![
            lopdf::content::Operation::new("BT", vec![]),
            lopdf::content::Operation::new("Tf", vec!["F1".into(), 24.into()]),
            lopdf::content::Operation::new("Td", vec![72.into(), 700.into()]),
            lopdf::content::Operation::new("Tj", vec![Object::string_literal("Hello PDF")]),
            lopdf::content::Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        content.encode().expect("content"),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Contents" => content_id,
        "Resources" => resources_id,
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).expect("serialize pdf");

    let document = extract_bytes(
        &bytes,
        ImportFormat::Pdf,
        "PDF 素材",
        &ImportLimits::default(),
    )
    .expect("pdf extraction");
    let text = document
        .blocks
        .iter()
        .map(|block| block.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(text.contains("Hello PDF"), "extracted text: {text}");
    assert!(
        document.blocks[0].locator.starts_with("pdf:page:1"),
        "page locator: {:?}",
        document.blocks[0].locator
    );
}
