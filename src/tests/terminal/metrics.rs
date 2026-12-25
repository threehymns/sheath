//! The cell the pane measures: its advance wide and its line box tall, from the font and the
//! display scale, since the backgrounds, the cursor and the shell's columns all follow it.

/// The pane's cell is the font's own cell: its advance wide, its line box tall. A guess here
/// makes the background rectangles, the cursor and the shell's column count disagree with the
/// glyphs, and glyphs that fill a cell stop tiling.
#[test]
fn the_cell_is_the_font_cell() {
    use crate::tests::helpers::*;
    let dir = long_folder(4);
    let mut rt = runtime(app(&dir));
    rt.state.term.open(dir.path().to_path_buf());
    rt.frame(1.0 / 60.0);
    // The headless runtime is a 2x display.
    let scale = 2.0;
    let kit = rune_theme_opencode::kit(rt.state.dark.get());
    let natural = kit.ty.mono.lh(0.0);
    assert!(
        (rt.state.term.cell * scale).fract().abs() < 0.01,
        "the cell is a whole number of device pixels: {}",
        rt.state.term.cell
    );
    assert!(
        (rt.state.term.line * scale).fract().abs() < 0.01,
        "and so is the row: {}",
        rt.state.term.line
    );
    let advance = rune::text::advance("M", natural);
    #[cfg(any(feature = "text-renderer", target_arch = "wasm32"))]
    {
        let drawn = rt.state.term.text_style(kit.ty.mono);
        assert!(
            (rune::text::advance("M", drawn) - rt.state.term.cell).abs() < 0.01,
            "the font is tracked to the cell, so a glyph advance is exactly one cell: {} vs {}",
            rune::text::advance("M", drawn),
            rt.state.term.cell
        );
    }
    assert!(
        (rt.state.term.cell * scale - (advance * scale).round()).abs() < 0.01,
        "the cell comes from the font's advance: {} vs {advance}",
        rt.state.term.cell
    );
    let (_, box_height) = rune::text::measure("M", &[], natural, None);
    assert!(
        (rt.state.term.line * scale - (box_height * scale).round()).abs() < 0.01,
        "the row is the font's own box, not the theme's paragraph measure: {} vs {box_height}",
        rt.state.term.line
    );
}

/// A font setting, or a display at another scale, simply takes effect: the cell comes from the
/// style the rows are drawn with on every poll, never from the first frame's measurement.
#[test]
fn a_new_font_or_scale_re_measures_the_cell() {
    use crate::tests::helpers::*;
    let dir = long_folder(4);
    let mut rt = runtime(app(&dir));
    rt.state.term.open(dir.path().to_path_buf());
    rt.frame(1.0 / 60.0);
    let kit = rune_theme_opencode::kit(rt.state.dark.get());
    let natural = kit.ty.mono.lh(0.0);
    let (cell, line) = (rt.state.term.cell, rt.state.term.line);
    let bigger = rune::TextStyle {
        size: natural.size + 3.0,
        ..natural
    };
    rt.state.term.measure(bigger, 2.0);
    assert!(
        rt.state.term.cell > cell && rt.state.term.line > line,
        "a larger font is a larger cell: {}x{} was {}x{}",
        rt.state.term.cell,
        rt.state.term.line,
        cell,
        line
    );
    rt.state.term.measure(natural, 1.0);
    assert!(
        (rt.state.term.cell * 1.0).fract().abs() < 0.01,
        "a 1x window gets a whole-pixel cell as well: {}",
        rt.state.term.cell
    );
}

/// The interface language follows the OS's first preferred language (`launch` passes it to
/// `rune::text::set_language`): switching it invalidates what was shaped in the old language,
/// while Latin text — whose forms no language changes — keeps its exact measure.
#[test]
fn a_language_switch_keeps_latin_measures_and_advances_the_epoch() {
    use crate::tests::helpers::*;

    // The chosen language is process-wide and other tests share the process: read the
    // current choice through a fresh text system (behind the global epoch, it reports
    // that choice), and restore it on every exit, panic included.
    struct Restore(Option<String>);
    impl Drop for Restore {
        fn drop(&mut self) {
            rune::text::set_language(self.0.as_deref());
        }
    }
    let mut probe =
        rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES);
    let prior = probe.current_language().map(|l| l.to_string());
    let _restore = Restore(prior.clone());
    let other = if prior.as_deref() == Some("ja") {
        "ko"
    } else {
        "ja"
    };

    let dir = long_folder(4);
    let mut rt = runtime(app(&dir));
    rt.state.term.open(dir.path().to_path_buf());
    rt.frame(1.0 / 60.0);
    let kit = rune_theme_opencode::kit(rt.state.dark.get());
    let style = kit.ty.mono.lh(0.0);

    // Settle the probe on the language in force, so the epoch snapshot below is not
    // moved by it merely catching up. The epoch a language switch advances is the text
    // system's own: following the global choice drops every layout shaped in the old
    // language, which is what `text_epoch` counts (the process-wide font epoch tracks
    // fonts and families, not language).
    probe.sync_external_fonts();
    let latin_before = rune::text::measure("notes.md", &[], style, None);
    let epoch_before = probe.text_epoch();

    rune::text::set_language(Some(other));
    probe.sync_external_fonts();

    let latin_after = rune::text::measure("notes.md", &[], style, None);
    assert_eq!(
        latin_after, latin_before,
        "a Latin name measures the same in any interface language"
    );
    assert_ne!(
        probe.text_epoch(),
        epoch_before,
        "set_language advances the epoch, dropping what the old language shaped"
    );
    assert_eq!(
        probe.current_language().map(|l| l.to_string()),
        Some(other.to_owned()),
        "the probe now shapes in the chosen language"
    );
    // The window itself still lays out under the new language.
    rt.frame(1.0 / 60.0);
}
