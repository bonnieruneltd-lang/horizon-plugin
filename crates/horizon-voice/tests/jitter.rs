use horizon_voice::{JitterBuffer, JitterFrame};

fn frame(sequence: u32, timestamp_ms: u32) -> JitterFrame {
    JitterFrame {
        sequence,
        timestamp_ms,
        payload: vec![sequence as u8],
    }
}

#[test]
fn frames_are_released_in_sequence_after_the_jitter_delay() {
    let mut buffer = JitterBuffer::new(40);
    assert!(buffer.push(frame(2, 20)));
    assert!(buffer.push(frame(1, 0)));
    assert_eq!(buffer.buffered(), 2);
    assert!(buffer.pop_ready(39).is_empty(), "deadline not reached");
    let ready = buffer.pop_ready(60);
    assert_eq!(ready.len(), 2);
    assert_eq!(ready[0].sequence, 1);
    assert_eq!(ready[1].sequence, 2);
    assert_eq!(buffer.buffered(), 0);
}

#[test]
fn late_frames_are_dropped_and_clear_resets_sequence_state() {
    let mut buffer = JitterBuffer::new(20);
    buffer.push(frame(5, 100));
    assert_eq!(buffer.pop_ready(200).len(), 1, "frame 5 plays");
    assert!(!buffer.push(frame(4, 80)), "frame 4 arrives after playout");
    assert_eq!(buffer.dropped_late(), 1);
    buffer.clear();
    assert!(buffer.push(frame(1, 0)), "clear resets the playout mark");
    assert_eq!(buffer.buffered(), 1);
}
