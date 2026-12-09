use super::*;
use crate::{
    frame::EditCommands,
    frame::Frame,
    lead_param::LeadParam,
    position::Position,
    terminal::{MockOp, MockTerminal, TermSize},
    trail_param::TrailParam,
};

#[test]
fn test_screen_new() {
    let screen = Screen::new(TermSize {
        width: 80,
        height: 24,
    });
    assert_eq!(screen.viewport.top_line, 0);
    assert_eq!(screen.viewport.offset, 0);
}

#[test]
fn test_build_line_content_normal() {
    let screen = Screen::new(TermSize {
        width: 80,
        height: 24,
    });
    let frame = Frame::from_str("LUDWIG", "hello world");
    let content = screen.build_line_content(&frame, 0, 0, 80);
    assert_eq!(content, "hello world");
}

#[test]
fn test_build_line_content_with_offset() {
    let screen = Screen::new(TermSize {
        width: 80,
        height: 24,
    });
    let frame = Frame::from_str("LUDWIG", "hello world");
    let content = screen.build_line_content(&frame, 0, 6, 80);
    assert_eq!(content, "world");
}

#[test]
fn test_build_line_content_eof_marker_blank_line() {
    let screen = Screen::new(TermSize {
        width: 80,
        height: 24,
    });
    let frame = Frame::from_str("LUDWIG", "hello\n");
    let lc = frame.line_count();
    // EOF marker appears on the last line if it is blank
    let content = screen.build_line_content(&frame, lc - 1, 0, 80);
    assert_eq!(content, "<End of File>   LUDWIG");
}

#[test]
fn test_build_line_content_eof_marker_nonblank_line() {
    let screen = Screen::new(TermSize {
        width: 80,
        height: 24,
    });
    let mut frame = Frame::from_str("LUDWIG", "hello\n");
    frame.set_dot(Position::new(1, 0));
    frame.cmd_insert_text(LeadParam::None, &TrailParam::from_str("/world"));
    let lc = frame.line_count();
    // EOF marker appears on the first line past the end
    let content = screen.build_line_content(&frame, lc, 0, 80);
    assert_eq!(content, "<End of File>   LUDWIG");
}

#[test]
fn test_build_line_content_past_eof() {
    let screen = Screen::new(TermSize {
        width: 80,
        height: 24,
    });
    let frame = Frame::from_str("LUDWIG", "hello");
    let content = screen.build_line_content(&frame, 5, 0, 80);
    assert_eq!(content, "");
}

#[test]
fn test_redraw_writes_all_lines() {
    let mut screen = Screen::new(TermSize {
        width: 80,
        height: 5,
    });
    let frame = Frame::from_str("LUDWIG", "line1\nline2\nline3");
    let mut term = MockTerminal::new(80, 5);

    // Invalidate so everything differs
    screen.invalidate();
    screen.redraw(&frame, &mut term);

    // Should have written content for 3 lines + EOF marker line
    // (line 4 is blank past EOF, same as cleared buffer)
    let write_ops: Vec<_> = term
        .ops
        .iter()
        .filter(|op| matches!(op, MockOp::WriteStr(_)))
        .collect();
    // At least the 3 content lines + EOF marker should have been written
    assert!(
        write_ops.len() >= 4,
        "Expected at least 4 writes, got: {:?}",
        write_ops
    );
}

#[test]
fn test_fixup_centers_on_redraw() {
    let mut screen = Screen::new(TermSize {
        width: 80,
        height: 10,
    });
    // Create a frame with many lines
    let text: String = (0..100).map(|i| format!("line{}\n", i)).collect();
    let mut frame = Frame::from_str("LUDWIG", &text);
    let mut term = MockTerminal::new(80, 10);

    // Move dot to line 50
    frame.set_dot(Position::new(50, 0));
    screen.fixup(&frame, &mut term);

    // Viewport should be centered around line 50
    assert!(screen.viewport.top_line > 0);
    assert!(screen.viewport.top_line <= 50);
}

#[test]
fn test_show_message() {
    let mut screen = Screen::new(TermSize {
        width: 80,
        height: 24,
    });
    let mut term = MockTerminal::new(80, 24);

    screen.show_message(&mut term, "Test message");
    assert_eq!(screen.msg_rows, 1);

    // Check that terminal ops include the message content
    assert!(
        term.ops
            .iter()
            .any(|op| matches!(op, MockOp::WriteStr(s) if s.contains("Test message")))
    );
}

#[test]
fn test_clear_message() {
    let mut screen = Screen::new(TermSize {
        width: 80,
        height: 5,
    });
    let frame = Frame::from_str("LUDWIG", "hello");
    let mut term = MockTerminal::new(80, 5);

    screen.msg_rows = 1;
    screen.clear_message(&frame, &mut term);
    assert_eq!(screen.msg_rows, 0);
}

#[test]
fn test_redraw_no_change_second_time() {
    let mut screen = Screen::new(TermSize {
        width: 80,
        height: 5,
    });
    let frame = Frame::from_str("LUDWIG", "line1\nline2\nline3");
    let mut term = MockTerminal::new(80, 5);

    // First redraw after invalidate
    screen.invalidate();
    screen.redraw(&frame, &mut term);

    // Second redraw without changes - should produce no terminal ops
    term.ops.clear();
    screen.redraw(&frame, &mut term);
    let write_ops: Vec<_> = term
        .ops
        .iter()
        .filter(|op| matches!(op, MockOp::WriteStr(_)))
        .collect();
    assert_eq!(
        write_ops.len(),
        0,
        "Expected no writes on unchanged redraw, got: {:?}",
        write_ops
    );
}

#[test]
fn test_scroll_up_uses_terminal_scroll() {
    let mut screen = Screen::new(TermSize {
        width: 20,
        height: 5,
    });
    // 10 lines so we can scroll
    let text: String = (0..10).map(|i| format!("line{}\n", i)).collect();
    let mut frame = Frame::from_str("LUDWIG", &text);
    let mut term = MockTerminal::new(20, 5);

    // Initial render to populate current buffer
    screen.invalidate();
    screen.fixup(&frame, &mut term);
    term.ops.clear();

    // Move dot below visible area to trigger scroll
    frame.set_dot(Position::new(5, 0));
    screen.fixup(&frame, &mut term);

    // Should have used terminal scroll_up
    assert!(
        term.ops.iter().any(|op| matches!(op, MockOp::ScrollUp(_))),
        "Expected ScrollUp in ops: {:?}",
        term.ops
    );
}

#[test]
fn test_scroll_down_uses_terminal_scroll() {
    let mut screen = Screen::new(TermSize {
        width: 20,
        height: 5,
    });
    let text: String = (0..10).map(|i| format!("line{}\n", i)).collect();
    let mut frame = Frame::from_str("LUDWIG", &text);
    let mut term = MockTerminal::new(20, 5);

    // Position viewport in the middle
    frame.set_dot(Position::new(5, 0));
    screen.fixup(&frame, &mut term);
    term.ops.clear();

    // Move dot above visible area to trigger scroll down
    frame.set_dot(Position::new(0, 0));
    screen.fixup(&frame, &mut term);

    assert!(
        term.ops
            .iter()
            .any(|op| matches!(op, MockOp::ScrollDown(_))),
        "Expected ScrollDown in ops: {:?}",
        term.ops
    );
}

#[test]
fn test_scroll_only_writes_new_rows() {
    let mut screen = Screen::new(TermSize {
        width: 20,
        height: 5,
    });
    // Use distinct line content so we can identify what was written
    let text: String = (0..10).map(|i| format!("LINE-{:02}\n", i)).collect();
    let mut frame = Frame::from_str("LUDWIG", &text);
    let mut term = MockTerminal::new(20, 5);

    // Initial render: shows lines 0-4
    screen.invalidate();
    screen.fixup(&frame, &mut term);
    term.ops.clear();

    // Move dot to line 5 (just past bottom). With v_margin=1 (height=5),
    // the fixup scrolls by delta+margin = 1+1 = 2 lines.
    // Viewport moves from lines 0-4 to lines 2-6.
    // Terminal scroll shifts 2 rows, revealing 2 new rows at the bottom.
    frame.set_dot(Position::new(5, 0));
    screen.fixup(&frame, &mut term);

    // Only the newly revealed lines should be written, not the
    // lines which were already on screen (just shifted by terminal scroll)
    let write_ops: Vec<_> = term
        .ops
        .iter()
        .filter_map(|op| match op {
            MockOp::WriteStr(s) => Some(s.clone()),
            _ => None,
        })
        .collect();

    // 2 newly revealed lines: LINE-05 and LINE-06 (due to margin)
    assert_eq!(
        write_ops.len(),
        2,
        "Expected 2 writes for new rows, got: {:?}",
        write_ops
    );
    assert!(
        write_ops[0].contains("LINE-05"),
        "Expected newly revealed line, got: {:?}",
        write_ops
    );
    assert!(
        write_ops[1].contains("LINE-06"),
        "Expected newly revealed line, got: {:?}",
        write_ops
    );
}

#[test]
fn test_drain_messages() {
    let mut screen = Screen::new(TermSize {
        width: 80,
        height: 24,
    });
    screen.output_line("hello");
    screen.output_line("world");
    let msgs = screen.drain_messages();
    assert_eq!(msgs, vec!["hello", "world"]);
    assert!(screen.messages.is_empty());
}
