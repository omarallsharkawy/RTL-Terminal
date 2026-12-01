//! The caret after Arabic text extends left across the spaces typed after it, but not across a
//! border or other content between the text and the cursor.
use cosmic_text::FontSystem;
use twitty::color::Palette;
use twitty::render::{CachedRow, RowCursor, RowShaper};
use twitty::terminal::Terminal;

const CW: f32 = 9.0;

fn anchor(text: &str, cursor_visible: bool) -> (f32, bool, usize) {
    let (row, col) = shaped(text, cursor_visible);
    let (x, extends_left) = row.cursor_anchor(col, CW);
    (x, extends_left, col)
}

/// Visual x-range of the glyph drawn for cell `col`.
fn glyph_span(row: &CachedRow, col: usize) -> (f32, f32) {
    let seg = row
        .segments
        .iter()
        .find(|s| col >= s.seg_start && col < s.seg_end)
        .expect("segment");
    let target = seg.cell_bytes[col - seg.seg_start];
    seg.buffer
        .layout_runs()
        .find_map(|run| {
            run.glyphs
                .iter()
                .find(|g| target >= g.start && target < g.end)
                .map(|g| (seg.seg_x + g.x, seg.seg_x + g.x + g.w))
        })
        .expect("glyph")
}

fn shaped(text: &str, cursor_visible: bool) -> (CachedRow, usize) {
    let mut term = Terminal::new(30, 3, |_| {});
    term.process_bytes(text.as_bytes());
    let (lines, cursor) = term.snapshot();
    let mut font_system = FontSystem::new();
    let palette = Palette::default();
    let mut shaper = RowShaper {
        font_system: &mut font_system,
        palette: &palette,
        font_px: 15.0,
        char_width: CW,
        line_height: 23.0,
        family: None,
    };
    let row_cursor = cursor_visible.then_some(RowCursor {
        col: cursor.col,
        block: false,
    });
    let segments = shaper.build_row(&lines[0], row_cursor);
    let row = CachedRow {
        blank_cells: lines[0].cells.iter().map(|c| c.is_blank()).collect(),
        segments,
        ..Default::default()
    };
    (row, cursor.col)
}

#[test]
fn caret_after_a_border_stays_on_its_cell() {
    // "مرحبا │ " with the cursor after the border: the caret belongs at its own cell, not
    // left of the Arabic word on the other side of the border.
    for visible in [true, false] {
        let (x, extends_left, col) = anchor("مرحبا │ ", visible);
        assert_eq!(col, 8);
        assert!(!extends_left, "caret must not jump across the border");
        assert!((x - col as f32 * CW).abs() < 0.5, "caret at {x}");
    }
}

#[test]
fn hidden_cursor_caret_still_follows_spaces_after_arabic() {
    // With the cursor hidden the row is shaped without it (no segment extension); the caret
    // (used for the IME preedit) still sits left of the Arabic word.
    let (x, extends_left, _) = anchor("> هلا  ", false);
    assert!(extends_left);
    assert!(x < 2.0 * CW + 0.5, "caret at {x}");
}

#[test]
fn caret_after_english_typed_into_arabic_sits_right_of_it() {
    // "❯ مرحبا hello": the phrase reads right to left, so "hello" is drawn left of the Arabic
    // word and the caret follows its last letter, between the two.
    let (row, col) = shaped("❯ مرحبا hello", true);
    assert_eq!(col, 13);
    let (x, extends_left) = row.cursor_anchor(col, CW);
    assert!(!extends_left);
    // Glyph widths depend on the platform's fonts: compare with the glyphs, not the grid.
    let last_letter = glyph_span(&row, 12);
    let arabic_left = (2..7)
        .map(|c| glyph_span(&row, c).0)
        .fold(f32::MAX, f32::min);
    assert!(
        (x - last_letter.1).abs() < 0.5,
        "caret at {x}, \"hello\" ends at {last_letter:?}"
    );
    assert!(
        x <= arabic_left + 0.5,
        "caret at {x}, Arabic starts at {arabic_left}"
    );
}

#[test]
fn caret_after_a_space_typed_after_arabic_sits_on_the_far_left() {
    // "❯ مرحبا hello يا ": the next Arabic word goes left of everything typed so far.
    let (row, col) = shaped("❯ مرحبا hello يا ", true);
    let (x, extends_left) = row.cursor_anchor(col, CW);
    assert!(extends_left);
    let leftmost_text = (2..17)
        .filter(|&c| c != 7 && c != 13)
        .map(|c| glyph_span(&row, c).0)
        .fold(f32::MAX, f32::min);
    assert!(
        x <= leftmost_text + 0.5,
        "caret at {x}, text starts at {leftmost_text}"
    );
}

#[test]
fn prompt_followed_by_a_no_break_space_stays_left_of_typed_arabic() {
    // Claude Code writes "❯" + U+00A0 before the input; the no-break space separates words like
    // a space, or "❯" would count as part of the Arabic word and the prompt would flip right.
    let (row, col) = shaped("❯\u{a0}هلا وسهلا ", true);
    let prompt = glyph_span(&row, 0);
    let text_left = (2..11)
        .filter(|&c| c != 5)
        .map(|c| glyph_span(&row, c).0)
        .fold(f32::MAX, f32::min);
    assert!(
        prompt.1 <= text_left + 0.5,
        "prompt {prompt:?}, text starts at {text_left}"
    );
    let (x, extends_left) = row.cursor_anchor(col, CW);
    assert!(extends_left);
    assert!(x >= prompt.1 - 0.5 && x <= text_left + 0.5, "caret at {x}");
}

#[test]
fn eight_spaces_between_arabic_words_on_active_input_do_not_jump_out() {
    // Typing 8+ spaces after an Arabic word and then another word on the active input row must
    // keep the phrase in one RTL segment instead of splitting into two separate columns.
    let (row, col) = shaped("❯ مرحبا        كلمة", true);
    assert_eq!(
        row.segments.len(),
        1,
        "active Arabic input must stay one segment"
    );
    let first_word_left = (2..7)
        .map(|c| glyph_span(&row, c).0)
        .fold(f32::MAX, f32::min);
    let second_word_right = (15..19)
        .map(|c| glyph_span(&row, c).1)
        .fold(0.0_f32, f32::max);
    assert!(
        second_word_right <= first_word_left + 1.0,
        "second Arabic word jumped right of first word: second_right={second_word_right}, first_left={first_word_left}"
    );
    let (x, extends_left) = row.cursor_anchor(col, CW);
    assert!(extends_left);
    assert!(x >= 0.0, "caret escaped negative x: {x}");
}

#[test]
fn software_inverse_cursor_after_many_spaces_stays_on_arabic_left() {
    // TUIs like opencode/claude/agy hide the hardware cursor and paint a single inverse-video
    // space cursor. Even after 8 spaces after Arabic text, it must stay attached on the left.
    let (row, _) = shaped("│ مرحبا        \x1b[7m \x1b[0m", false);
    let seg = row
        .segments
        .iter()
        .find(|s| s.has_rtl)
        .expect("Arabic RTL segment");
    assert_eq!(
        seg.seg_start, 2,
        "box border at col 0 must stay outside segment"
    );
    assert_eq!(
        seg.seg_end, 16,
        "inverse-video cursor at col 15 must stay in segment"
    );
    let cursor_span = glyph_span(&row, 15);
    let arabic_left = (2..7)
        .map(|c| glyph_span(&row, c).0)
        .fold(f32::MAX, f32::min);
    assert!(
        cursor_span.1 <= arabic_left + 1.0,
        "software cursor jumped right of Arabic: cursor={cursor_span:?}, arabic_left={arabic_left}"
    );
    assert!(
        cursor_span.0 >= 2.0 * CW - 0.5,
        "software cursor crossed box border: {cursor_span:?}"
    );
}

#[test]
fn spaces_after_arabic_punctuation_never_escape_box_border() {
    let (row, col) = shaped("│ مرحبا،      ", true);
    let (x, extends_left) = row.cursor_anchor(col, CW);
    assert!(extends_left);
    assert!(
        x >= 2.0 * CW - 0.5,
        "caret crossed left of box border at col 0: x={x}"
    );
}

#[test]
fn slash_after_spaces_following_arabic_stays_on_the_far_left() {
    // Repro from agy TUI: typing "> هلا وسهلا    /" (or "؟", "!") must keep visual order:
    // ">" on the left, then the symbol, then spaces, then "وسهلا", then "هلا" on the right.
    for sym in ['/', '!', '؟'] {
        let input = format!("> هلا وسهلا    {sym}");
        let (row, col) = shaped(&input, true);
        let prompt = glyph_span(&row, 0);
        let first_word = (2..5)
            .map(|c| glyph_span(&row, c))
            .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
        let second_word = (6..11)
            .map(|c| glyph_span(&row, c))
            .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
        let symbol = glyph_span(&row, 15);
        let (caret_x, _) = row.cursor_anchor(col, CW);
        assert!(
            prompt.1 <= symbol.0 + 0.5,
            "sym={sym:?}: prompt {prompt:?} must stay left of symbol {symbol:?}"
        );
        assert!(
            symbol.1 <= second_word.0 + 0.5,
            "sym={sym:?}: symbol {symbol:?} must stay left of second Arabic word {second_word:?}"
        );
        assert!(
            second_word.1 <= first_word.0 + 0.5,
            "sym={sym:?}: second Arabic word {second_word:?} must stay left of first Arabic word {first_word:?}"
        );
        assert!(
            caret_x <= symbol.0 + 0.5,
            "sym={sym:?}: caret {caret_x} must sit on left edge of symbol {symbol:?}"
        );
    }
}

#[test]
fn arabic_paragraph_right_aligns_and_spaces_move_caret_left() {
    let mut term = Terminal::new(40, 4, |_| {});
    term.process_bytes("وعليكم السلام\r\nHi there\r\n".as_bytes());
    let (lines, _) = term.snapshot();
    let mut font_system = FontSystem::new();
    let palette = Palette::default();
    let mut shaper = RowShaper {
        font_system: &mut font_system,
        palette: &palette,
        font_px: 15.0,
        char_width: CW,
        line_height: 23.0,
        family: None,
    };
    let ar_segs = shaper.build_row_with_options(&lines[0], None, false, true);
    let en_segs = shaper.build_row_with_options(&lines[1], None, false, true);
    assert!(
        ar_segs[0].seg_x > 100.0,
        "Arabic paragraph must right-align near pane edge, got seg_x={}",
        ar_segs[0].seg_x
    );
    assert_eq!(
        en_segs[0].seg_x, 0.0,
        "English paragraph must stay left-aligned"
    );

    // Trailing spaces on right-aligned Arabic keep moving the caret leftward cleanly.
    let mut t1 = Terminal::new(40, 4, |_| {});
    t1.process_bytes("هلا".as_bytes());
    let (l1, c1) = t1.snapshot();
    let s1 = shaper.build_row_with_options(
        &l1[0],
        Some(RowCursor {
            col: c1.col,
            block: false,
        }),
        false,
        true,
    );
    let r1 = CachedRow::new(l1[0].hash, &l1[0], s1, Vec::new(), CW);
    let (x1, _) = r1.cursor_anchor(c1.col, CW);

    let mut t2 = Terminal::new(40, 4, |_| {});
    t2.process_bytes("هلا   ".as_bytes());
    let (l2, c2) = t2.snapshot();
    let s2 = shaper.build_row_with_options(
        &l2[0],
        Some(RowCursor {
            col: c2.col,
            block: false,
        }),
        false,
        true,
    );
    let r2 = CachedRow::new(l2[0].hash, &l2[0], s2, Vec::new(), CW);
    let (x2, _) = r2.cursor_anchor(c2.col, CW);
    assert!(
        x2 < x1 - 4.0,
        "typing 3 spaces after Arabic must move caret left: x_before={x1}, x_after={x2}"
    );
}

#[test]
fn prompt_prefixed_first_strong_rtl_right_aligns_and_mixed_english_never_collides() {
    let mut font_system = FontSystem::new();
    let palette = Palette::default();
    let mut shaper = RowShaper {
        font_system: &mut font_system,
        palette: &palette,
        font_px: 15.0,
        char_width: CW,
        line_height: 23.0,
        family: None,
    };
    let shape_auto = |shaper: &mut RowShaper<'_>, text: &str, cursor_visible: bool| {
        let mut term = Terminal::new(50, 3, |_| {});
        term.process_bytes(text.as_bytes());
        let (lines, cursor) = term.snapshot();
        let row_cursor = cursor_visible.then_some(RowCursor {
            col: cursor.col,
            block: false,
        });
        let segments = shaper.build_row_with_options(&lines[0], row_cursor, false, true);
        let row = CachedRow::new(lines[0].hash, &lines[0], segments, Vec::new(), CW);
        (row, lines[0].clone(), cursor.col)
    };

    // 1. Prompt + Arabic (`> هلا`) moves as one right-aligned RTL line: `>` sits on the far right
    //    (mirrored by BiDi) and `هلا` sits right beside it on the left, matching the indented reply.
    let (prompt_row, _, _) = shape_auto(&mut shaper, "> هلا", false);
    let (reply_row, _, _) = shape_auto(&mut shaper, "  أهلاً بك!", false);
    assert_eq!(prompt_row.segments.len(), 1);
    assert!(prompt_row.segments[0].seg_x > 200.0);
    let prompt_glyph = glyph_span(&prompt_row, 0);
    let hala_span = (2..5)
        .map(|c| glyph_span(&prompt_row, c))
        .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
    assert!(
        hala_span.1 <= prompt_glyph.0 + 0.5,
        "prompt {prompt_glyph:?} must sit right of Arabic {hala_span:?}"
    );
    let reply_right = (reply_row.segments[0].seg_start..reply_row.segments[0].seg_end)
        .map(|c| glyph_span(&reply_row, c).1)
        .fold(0.0_f32, f32::max);
    assert!(
        (hala_span.1 - reply_right).abs() < CW * 1.5,
        "prompt Arabic right={} should align closely with reply right={reply_right}",
        hala_span.1
    );

    // 2. Arabic first then English then Arabic (`> هلا docker و git`): right-aligned as one RTL
    //    line (`git` <- `و` <- `docker` <- `هلا` <- `<`) with zero overlap, both typing & finished.
    for typing in [true, false] {
        let (row, _, _) = shape_auto(&mut shaper, "> هلا docker و git", typing);
        assert_eq!(row.segments.len(), 1, "typing={typing}");
        assert!(row.segments[0].seg_x > 100.0);
        let prompt = glyph_span(&row, 0);
        let hala = (2..5)
            .map(|c| glyph_span(&row, c))
            .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
        let docker = (6..12)
            .map(|c| glyph_span(&row, c))
            .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
        let waw = glyph_span(&row, 13);
        let git = (15..18)
            .map(|c| glyph_span(&row, c))
            .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
        assert!(git.1 <= waw.0 + 0.5, "git {git:?} vs waw {waw:?}");
        assert!(waw.1 <= docker.0 + 0.5, "waw {waw:?} vs docker {docker:?}");
        assert!(
            docker.1 <= hala.0 + 0.5,
            "docker {docker:?} vs hala {hala:?}"
        );
        assert!(
            hala.1 <= prompt.0 + 0.5,
            "hala {hala:?} vs prompt {prompt:?}"
        );
    }

    // 3. Arabic first followed by many English words (`> هلا docker build compose test`) stays
    //    right-aligned even after Enter (`typing = false`).
    let (many_en, _, _) = shape_auto(&mut shaper, "> هلا docker build compose test", false);
    assert_eq!(many_en.segments.len(), 1);
    assert!(many_en.segments[0].seg_x > 50.0);

    // 4. First strong word is English -> stays LEFT-aligned (`> hello مرحبا`, `~/Projects > هلا`,
    //    quoted Arabic filename in English error).
    for ltr_line in [
        "> hello مرحبا",
        "~/Projects > هلا",
        "\"ملف_مش_موجود\": No such file",
    ] {
        let (row, _, _) = shape_auto(&mut shaper, ltr_line, false);
        assert_eq!(
            row.segments[0].seg_x, 0.0,
            "{ltr_line:?} must stay left-aligned"
        );
        assert_eq!(row.segments.len(), 1);
    }

    // 5. Colored shell home prompt (`~ ❯ هلا`) moves to the right together: `هلا` <- `❮` <- `~`.
    let (home_row, _, _) = shape_auto(&mut shaper, "\x1b[34m~\x1b[0m \x1b[32m❯\x1b[0m هلا", false);
    assert_eq!(home_row.segments.len(), 1);
    assert!(home_row.segments[0].seg_x > 200.0);
    let tilde = glyph_span(&home_row, 0);
    let arrow = glyph_span(&home_row, 2);
    let home_hala = (4..7)
        .map(|c| glyph_span(&home_row, c))
        .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
    assert!(
        home_hala.1 <= arrow.0 + 0.5,
        "Arabic {home_hala:?} must sit left of prompt arrow {arrow:?}"
    );
    assert!(
        arrow.1 <= tilde.0 + 0.5,
        "prompt arrow {arrow:?} must sit left of tilde {tilde:?}"
    );

    // 6. Bullet-prefixed Arabic (`• الخطوة الأولى`) right-aligns with the bullet on the right.
    let (bullet_row, _, _) = shape_auto(&mut shaper, "• الخطوة الأولى", false);
    assert_eq!(bullet_row.segments.len(), 1);
    assert!(bullet_row.segments[0].seg_x > 150.0);
    let bullet = glyph_span(&bullet_row, 0);
    let word = (2..8)
        .map(|c| glyph_span(&bullet_row, c))
        .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
    assert!(
        word.1 <= bullet.0 + 1.0,
        "bullet {bullet:?} should sit right of Arabic {word:?}"
    );

    // 7. Typing spaces after `> هلا` moves caret leftward smoothly.
    let (s_before, _, c_before) = shape_auto(&mut shaper, "> هلا", true);
    let (s_after, _, c_after) = shape_auto(&mut shaper, "> هلا   ", true);
    let (x_before, _) = s_before.cursor_anchor(c_before, CW);
    let (x_after, _) = s_after.cursor_anchor(c_after, CW);
    assert!(
        x_after < x_before - 4.0 && x_after >= 0.0,
        "caret before={x_before}, after={x_after}"
    );

    // 8. Uniform tinted background bar leaves zero hole at cols 0..5 when `> هلا` right-aligns.
    let bar_input = format!("\x1b[48;2;30;30;40m> هلا{}\x1b[0m", " ".repeat(45));
    let (bar_row, bar_line, _) = shape_auto(&mut shaper, &bar_input, false);
    let quads = twitty::render::build_row_quads(
        &palette,
        false,
        (CW, 23.0, 15.0),
        &bar_line,
        &bar_row.segments,
    );
    for col in 0..5 {
        let gx = col as f32 * CW + 1.0;
        assert!(
            quads.iter().any(|&(x, _, w, _, _)| gx >= x && gx < x + w),
            "vacated column {col} missing bar background quad"
        );
    }
}

#[test]
fn rtl_right_alignment_respects_opencode_box_and_sidebar_bounds() {
    let mut font_system = FontSystem::new();
    let palette = Palette::default();
    let mut shaper = RowShaper {
        font_system: &mut font_system,
        palette: &palette,
        font_px: 15.0,
        char_width: CW,
        line_height: 23.0,
        family: None,
    };
    let shape_wide = |shaper: &mut RowShaper<'_>, text: &str| {
        let mut term = Terminal::new(100, 3, |_| {});
        term.process_bytes(text.as_bytes());
        let (lines, _) = term.snapshot();
        let segments = shaper.build_row_with_options(&lines[0], None, false, true);
        let row = CachedRow::new(lines[0].hash, &lines[0], segments, Vec::new(), CW);
        (row, lines[0].clone())
    };

    // 1. Centered OpenCode input box (cols 20..80, left border `┃` at col 20, tinted bg 20..80):
    //    `هلا` right-aligns inside the box (never leaking past col 80) and leaves no bg hole.
    let centered = format!(
        "{}\x1b[48;2;40;36;54m┃  هلا{}\x1b[0m",
        " ".repeat(20),
        " ".repeat(54)
    );
    let (box_row, box_line) = shape_wide(&mut shaper, &centered);
    assert_eq!(box_row.segments.len(), 1);
    let box_seg = &box_row.segments[0];
    let box_right = (box_seg.seg_start..box_seg.seg_end)
        .map(|c| glyph_span(&box_row, c).1)
        .fold(0.0_f32, f32::max);
    assert!(
        box_seg.seg_x > 50.0 * CW && box_right <= 80.0 * CW + 0.5,
        "box Arabic must right-align inside cols 20..80: seg_x={}, right={box_right}",
        box_seg.seg_x
    );
    let box_quads = twitty::render::build_row_quads(
        &palette,
        false,
        (CW, 23.0, 15.0),
        &box_line,
        &box_row.segments,
    );
    for col in 23..26 {
        let gx = col as f32 * CW + 1.0;
        assert!(
            box_quads
                .iter()
                .any(|&(x, _, w, _, _)| gx >= x && gx < x + w),
            "vacated box column {col} missing box background quad"
        );
    }

    // 2. Chat pane (cols 0..68, default bg) beside tinted right sidebar (cols 68..100):
    //    `هلا! كيف أقدر أساعدك؟` must right-align inside cols 0..68 (NEVER crossing into sidebar)
    //    and must NOT paint a stray sidebar-colored rectangle at cols 4..25!
    let with_sidebar = format!(
        "    هلا! كيف أقدر أساعدك؟{}\x1b[48;2;45;40;60m{}\x1b[0m",
        " ".repeat(43),
        " ".repeat(32)
    );
    let (chat_row, chat_line) = shape_wide(&mut shaper, &with_sidebar);
    assert_eq!(chat_row.segments.len(), 1);
    let chat_seg = &chat_row.segments[0];
    let chat_right = (chat_seg.seg_start..chat_seg.seg_end)
        .map(|c| glyph_span(&chat_row, c).1)
        .fold(0.0_f32, f32::max);
    assert!(
        chat_seg.seg_x > 30.0 * CW && chat_right <= 68.0 * CW + 0.5,
        "chat reply crossed into right sidebar: seg_x={}, right={chat_right} (sidebar starts at {})",
        chat_seg.seg_x,
        68.0 * CW
    );
    let chat_quads = twitty::render::build_row_quads(
        &palette,
        false,
        (CW, 23.0, 15.0),
        &chat_line,
        &chat_row.segments,
    );
    for col in 4..20 {
        let gx = col as f32 * CW + 1.0;
        assert!(
            !chat_quads
                .iter()
                .any(|&(x, _, w, _, _)| gx >= x && gx < x + w),
            "stray background quad bled from right sidebar into col {col}"
        );
    }

    // 3. Multi-segment row: Arabic bubble on left (`┃  هلا` in cols 2..66) + English sidebar
    //    label (`Context` in cols 70..100) on the same row: Arabic right-aligns inside cols 2..66,
    //    English stays left-aligned at col 70.
    let split_row_input = format!(
        "  \x1b[48;2;40;36;54m┃  هلا{}\x1b[0m  \x1b[48;2;45;40;60m  Context{}\x1b[0m",
        " ".repeat(58),
        " ".repeat(21)
    );
    let (split_row, _) = shape_wide(&mut shaper, &split_row_input);
    // On platforms whose default monospace advance differs from CW (e.g. Windows Consolas),
    // the LTR "Context" run may grid-lock per cell; either way the RTL bubble is segment 0
    // and the first sidebar glyph stays pinned at col 70.
    assert!(split_row.segments.len() >= 2);
    let left_seg = &split_row.segments[0];
    let right_seg = &split_row.segments[1];
    assert!(left_seg.has_rtl && left_seg.seg_x > 40.0 * CW && left_seg.seg_x < 66.0 * CW);
    assert!(!right_seg.has_rtl && (right_seg.seg_x - 70.0 * CW).abs() < 0.5);

    // 4. Right sidebar Arabic heading (`ترحيب سريع` in cols 68..100) right-aligns inside sidebar.
    let sidebar_ar = format!(
        "{}\x1b[48;2;45;40;60m  ترحيب سريع{}\x1b[0m",
        " ".repeat(68),
        " ".repeat(20)
    );
    let (sb_row, _) = shape_wide(&mut shaper, &sidebar_ar);
    assert_eq!(sb_row.segments.len(), 1);
    assert!(sb_row.segments[0].seg_x > 80.0 * CW);

    // 5. Borderless two-column table/status bar (`مرحبا            Value`) must NOT right-align.
    let (table_row, _) = shape_wide(&mut shaper, "مرحبا            Value");
    assert!(table_row.segments.len() >= 2);
    assert_eq!(table_row.segments[0].seg_x, 0.0);

    // 6. Alternate screen flag (`?1049h`) is tracked on LineData so `PrimaryOnly` skips alt-screen
    //    TUIs while `Auto` aligns them inside their container bounds.
    let mut alt_term = Terminal::new(60, 3, |_| {});
    alt_term.process_bytes(b"\x1b[?1049h");
    alt_term.process_bytes("هلا".as_bytes());
    let (alt_lines, _) = alt_term.snapshot();
    assert!(alt_lines[0].alt_screen);
    assert!(twitty_core::text::shaper::RtlAlignMode::Auto.applies_to_line(alt_lines[0].alt_screen));
    assert!(!twitty_core::text::shaper::RtlAlignMode::PrimaryOnly
        .applies_to_line(alt_lines[0].alt_screen));
    assert!(twitty_core::text::shaper::RtlAlignMode::PrimaryOnly.applies_to_line(false));
    assert!(!twitty_core::text::shaper::RtlAlignMode::Left.applies_to_line(false));
}

#[test]
fn spaces_after_english_word_inside_arabic_line_never_walk_over_arabic() {
    let mut font_system = FontSystem::new();
    let palette = Palette::default();
    let mut shaper = RowShaper {
        font_system: &mut font_system,
        palette: &palette,
        font_px: 15.0,
        char_width: CW,
        line_height: 23.0,
        family: None,
    };
    let shape_auto = |shaper: &mut RowShaper<'_>, text: &str, cursor_visible: bool| {
        let mut term = Terminal::new(60, 3, |_| {});
        term.process_bytes(text.as_bytes());
        let (lines, cursor) = term.snapshot();
        let row_cursor = cursor_visible.then_some(RowCursor {
            col: cursor.col,
            block: false,
        });
        let segments = shaper.build_row_with_options(&lines[0], row_cursor, false, true);
        let row = CachedRow::new(lines[0].hash, &lines[0], segments, Vec::new(), CW);
        (row, cursor.col)
    };

    // 1. Typing spaces after `تمام ineeed` (`تمام ineeed ` and `تمام ineeed   `) must place the
    //    caret to the LEFT of `ineeed`, never colliding rightward over `تمام`.
    for (input, visible) in [
        ("تمام ineeed ", true),
        ("تمام ineeed   ", true),
        ("تمام ineeed  ", false),
    ] {
        let (row, col) = shape_auto(&mut shaper, input, visible);
        let en = (5..11)
            .map(|c| glyph_span(&row, c))
            .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
        let ar = (0..4)
            .map(|c| glyph_span(&row, c))
            .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
        let (caret_x, extends_left) = row.cursor_anchor(col, CW);
        assert!(
            en.1 <= ar.0 + 0.5,
            "{input:?}: English {en:?} overlapped Arabic {ar:?}"
        );
        assert!(
            extends_left && caret_x <= en.0 + 0.5,
            "{input:?} (visible={visible}): caret ({caret_x}, left={extends_left}) walked right of English {en:?} toward Arabic {ar:?}"
        );
    }

    // 2. Typing Arabic after `تمام ineeed ` (`تمام ineeed هلا`) keeps clean non-overlapping gaps
    //    between `هلا`, `ineeed`, and `تمام`.
    let (row, col) = shape_auto(&mut shaper, "تمام ineeed هلا", true);
    let first_ar = (0..4)
        .map(|c| glyph_span(&row, c))
        .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
    let en = (5..11)
        .map(|c| glyph_span(&row, c))
        .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
    let second_ar = (12..15)
        .map(|c| glyph_span(&row, c))
        .fold((f32::MAX, f32::MIN), |(l, r), (a, b)| (l.min(a), r.max(b)));
    assert!(
        second_ar.1 < en.0 - 2.0,
        "expected visible space between second Arabic {second_ar:?} and English {en:?}"
    );
    assert!(
        en.1 < first_ar.0 - 2.0,
        "expected visible space between English {en:?} and first Arabic {first_ar:?}"
    );
    let (caret_x, extends_left) = row.cursor_anchor(col, CW);
    assert!(extends_left && caret_x <= second_ar.0 + 0.5);
}
