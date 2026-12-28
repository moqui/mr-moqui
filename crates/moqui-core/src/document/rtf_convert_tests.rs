//! An RTF file made a page (plans/File-Opening.md, step A7): as Word writes it, and as the small programs do.

use super::*;

/// The page of an RTF file with this body, and the codes of its notes.
fn rtf(body: &str) -> (String, Vec<&'static str>) {
    let made = made("a.rtf", format!("{{\\rtf1\\ansi {body}}}").as_bytes()).unwrap();
    (made.sections[0].markdown.clone(), made.notes.into_keys().collect())
}

/// Words, tables ahead of the text and doubled pictures as Word has them.
#[cfg(feature = "image")]
#[test]
fn a_word_rtf_keeps_its_structure() {
    let hex = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let head = r"{\fonttbl{\f0\froman\fcharset0 Times New Roman{\*\falt Times};}{\f3\ftech\fcharset2 Symbol;}{\f9\fcharset204 Arial Cyr;}}
        {\colortbl;\red0\green0\blue0;}
        {\stylesheet{\ql\fs24 \snext0 Normal;}{\s1\ql\b\fs32 \sbasedon0 \snext0 heading 1;}{\s2\b\i\sbasedon1 My head;}
        {\*\cs10 \additive Default Paragraph Font;}{\s15\b\fs56 \sbasedon0 Title,The title;}{\s16\i \sbasedon0 Quote;}{\*\cs17\f2 HTML Code;}}
        {\*\listtable{\list\listtemplateid1\listhybrid
        {\listlevel\levelnfc0\levelnfcn0\levelstartat3{\leveltext\leveltemplateid1\'02\'00.;}{\levelnumbers\'01;}\fi-360}
        {\listlevel\levelnfc23\levelnfcn23\levelstartat1{\leveltext\'01\u-3913 ?;}{\levelnumbers;}\f3}{\listname ;}\listid77}
        {\list{\listlevel\levelnfc4\levelstartat1{\leveltext\'03(\'00);}{\levelnumbers\'02;}}\listid78}}
        {\*\listoverridetable{\listoverride\listid77\listoverridecount0\ls1}
        {\listoverride\listid78\listoverridecount1{\lfolevel\listoverridestartat\levelstartat5}\ls2}}
        {\info{\title The caf\'e9 file}{\author Me}{\creatim\yr2026}}\sectd
        {\header\pard {\field{\*\fldinst PAGE}{\fldrslt 1}} Private\par}";
    let row = |cells: &str| format!(r"\trowd\trleft-108 {cells}\pard\intbl ");
    let picture = format!(
        r"{{\*\shppict{{\pict{{\*\picprop{{\sp{{\sn wzDescription}}{{\sv A dot}}}}}}\picw4\pngblip{{\*\blipuid 0011}}{}}}}}{{\nonshppict{{\pict\wmetafile8 0100}}}}",
        hex(&png(1))
    );
    let floating = format!(
        r"{{\shp{{\*\shpinst\shpleft1{{\sp{{\sn pib}}{{\sv {{\pict\pngblip {}}}}}}}{{\sp{{\sn wzDescription}}{{\sv A map}}}}}}{{\shprslt{{\*\do\dptxbx{{\dptxbxtext again\par}}}}}}}}",
        hex(&png(2))
    );
    let boxed = r"{\shp{\*\shpinst{\sp{\sn shapeType}{\sv 202}}{\shptxt \pard\plain In the box\par}}{\shprslt{\pict\wmetafile8 01}}}";
    let field = |instruction: &str, shown: &str| {
        format!(r"{{\field\fldedit{{\*\fldinst {{\cs17 {instruction}}}}}{{\fldrslt {{{shown}}}}}}}")
    };
    let body = [
        r"\pard\plain \s15\b\fs56 {Our \i terms\par}".to_string(),
        field(r#"TOC \\o "1-3""#, r"\pard\plain Money\tab 1\par"),
        r"\pard\plain \s2\outlinelevel1\b\i {\listtext\pard\plain a)\tab}\ls2 {Money\par}".to_string(),
        r"\pard\plain {\b He}{\b\insrsid1 llo}{ \{you\}}{\v secret}{\deleted\revauthdel1 old}{\cs17 x = 1} \f9\'cf\'f0\'e8\plain\u8212\'97 \uc2\u23383\'8e\'9a!\par".to_string(),
        format!(
            r"{} {} {} {{\f3\'b3}}{}\par",
            field(r#"HYPERLINK "https://x.example/a?b" \\l "p 1""#, r"\ul the site"),
            field(r#"HYPERLINK \\l "near""#, "near"),
            field(r#"SYMBOL 252 \\f "Wingdings" \\s 10"#, r"\f3 x"),
            field(r#"SYMBOL 9 \\f "Webdings""#, ""),
        ),
        r"{\*\bkmkstart a}\pard\ls1\ilvl0 {\listtext 3.\tab}three\par {\listtext \'b7\tab}\ilvl1 dot\par\ilvl0 {\listtext 4.\tab}four\par".to_string(),
        r"\pard\ls2 {\listtext (e)\tab}five\par".to_string(),
        r"\pard\plain \s16\i Said {\b so}\par\pard\plain ".to_string(),
        format!(
            r"Word{{\cs9\super\chftn}}{{\footnote\pard\plain {{\super\chftn}} See {{\b B}}.\par}} on{{\chatn{{\*\annotation Remark}}}}{{\footnote\ftnalt End.}}{{\object\objemb{{\*\objdata 01}}{{\result x}}}}\par {picture} {floating}{boxed}\par"
        ),
        row(r"\clmgf\cellx4000\cellx8000"),
        r"wide\cell b\cell\row ".to_string(),
        row(r"\clvmgf\cellx2010\cellx3990\cellx8000"),
        r"tall\cell \pard\intbl\itap2 in\nestcell{\*\nesttableprops\trowd\cellx9\nestrow}{\nonesttables\par}\pard\intbl out\par more\cell {\listtext \'b7\tab}\ls1\ilvl1 c\cell\row ".to_string(),
        r"\pard {\mmath{\*\moMath{\mf{\mfPr{\mctrlPr x}}{\mnum{\mr a}}{\mden{\mr b}}}{\md{\mdPr{\mchr |}}{\me{\mr c}}}}{\mmathPict{\pict\pngblip 00}}}\page end".to_string(),
    ]
    .concat();
    let file = format!("{{\\rtf1\\ansi\\ansicpg1252\\deff0{head}{body}}}\0").into_bytes();
    let made = made("a.rtf", &file).unwrap();
    assert_eq!((made.format.as_str(), made.title.as_str()), ("rtf", "Our terms"));
    assert_eq!(
        made.sections[0].markdown,
        "# Our *terms*\n\n## Money\n\n**Hello** {you}`x = 1` При— 字!\n\n[the site](https://x.example/a?b#p%201) near ✓ ≥\n\n\
         3. three\n   - dot\n4. four\n\n6) five\n\n> Said **so**\n>\n\nWord\\[1\\] on\\[2\\]\n\n\
         ![A dot](_attachments/picture.png) ![A map](_attachments/picture-2.png)\n\nIn the box\n\n\
         | wide |  | b |\n| --- | --- | --- |\n| tall | in<br>out<br>more | • c |\n\na/b(\\|c)  \nend\n\n\
         ---\n\n1. See **B**.\n2. End.\n"
    );
    assert_eq!(filenames(&made), ["picture.png", "picture-2.png"]);
    assert_eq!(
        notes(&made),
        [
            ("comments", 1),
            ("deleted", 1),
            ("equations", 1),
            ("headers", 1),
            ("headingNumbers", 1),
            ("hidden", 1),
            ("linksAsWords", 1),
            ("numbering", 1),
            ("objects", 1),
            ("symbols", 1),
        ]
    );
    let apart = crate::apart::tests::apart(|| super::made("a.rtf", &file));
    assert_eq!(apart, Ok(made));
}

/// Programs that write no tables of styles and lists, and those that write little else.
#[test]
fn a_small_program_s_rtf_is_a_page_too() {
    // Apple's end a paragraph with a backslash before the end of the line
    let apple = "{\\fonttbl\\f0\\fswiss\\fcharset0 Helvetica;\\f1\\fnil\\fcharset2 Symbol;}\n\\pard\\f0\\b One\\\n\\b0 two\\\r\n\\\nthree\\\t3";
    assert_eq!(rtf(apple).0, "**One**\n\ntwo\n\nthree 3\n");
    // WordPad gives the sign of each item beside it alone
    let wordpad = r"{\pntext\'B7\tab}{\*\pn\pnlvlblt{\pntxtb\'B7}}a\par{\pntext\'B7\tab}b\par\pard{\pntext 7.\tab}c\par{\pntext 8.\tab}d\par
        \pard x\par{\pntext i.\tab}e\par{\pntext ii.\tab}f\par";
    assert_eq!(
        rtf(wordpad),
        (
            "- a\n- b\n\n7. c\n8. d\n\nx\n\n1. e\n2. f\n".to_string(),
            vec!["numbering"]
        )
    );
    // no table around a cell, and a row that does not end
    assert_eq!(
        rtf(r"\trowd\cellx9 a\cell b\cell\row c\cell").0,
        "| a | b |\n| --- | --- |\n| c |  |\n"
    );
    assert_eq!(rtf(r"\intbl a\par\pard b").0, "a\n\nb\n");
    // a code page of its own, and none that is known
    let old = "{\\fonttbl{\\f1\\fcharset128 MS;}{\\f2\\fcharset255 OEM;}}{\\f1 \\'83\\'65\\'83X}{\\f2 \\'e9}";
    assert_eq!(rtf(old), ("\u{30c6}\u{30b9}é\n".to_string(), vec!["codePage"]));
    assert_eq!(rtf(r"\u-10179?\u-8704?\u-10179?x\u128512?").0, "😀\u{fffd}x😀\n");
}

/// A file that would take more than a page has, and one that is no RTF.
#[test]
fn an_rtf_past_a_limit_is_refused() {
    let refused = |body: String| made("a.rtf", format!("{{\\rtf1 {body}}}").as_bytes()).err();
    assert_eq!(refused("a".repeat(PAGE + 1)), Some("limit"));
    assert_eq!(refused(r"\cell".repeat(PAGE)), Some("limit"));
    assert_eq!(refused("{".repeat(200)), Some("limit"));
    assert_eq!(refused(r"\bin9 a".to_string()), Some("malformed"));
    assert_eq!(refused("}".to_string()), Some("malformed"));
    assert_eq!(made("a.rtf", b"plain").err(), Some("malformed"));
}
