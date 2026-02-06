use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

pub(crate) fn encode_key_event(event: KeyEvent) -> Option<Vec<u8>> {
    let mut output = Vec::new();
    if event.modifiers.contains(KeyModifiers::ALT) {
        output.push(0x1b);
    }

    let bytes = encode_without_alt(event)?;
    output.extend(bytes);
    Some(output)
}

fn encode_without_alt(event: KeyEvent) -> Option<Vec<u8>> {
    if event.modifiers.contains(KeyModifiers::CONTROL) {
        if let KeyCode::Char(c) = event.code {
            return encode_control_char(c).map(|byte| vec![byte]);
        }
    }

    let bytes = match event.code {
        KeyCode::Char(c) => c.to_string().into_bytes(),
        KeyCode::Enter => vec![b'\r'],
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Tab => vec![b'\t'],
        KeyCode::BackTab => b"\x1b[Z".to_vec(),
        KeyCode::Esc => vec![0x1b],
        KeyCode::Up => b"\x1b[A".to_vec(),
        KeyCode::Down => b"\x1b[B".to_vec(),
        KeyCode::Right => b"\x1b[C".to_vec(),
        KeyCode::Left => b"\x1b[D".to_vec(),
        KeyCode::Home => b"\x1b[H".to_vec(),
        KeyCode::End => b"\x1b[F".to_vec(),
        KeyCode::PageUp => b"\x1b[5~".to_vec(),
        KeyCode::PageDown => b"\x1b[6~".to_vec(),
        KeyCode::Delete => b"\x1b[3~".to_vec(),
        KeyCode::Insert => b"\x1b[2~".to_vec(),
        KeyCode::F(1) => b"\x1bOP".to_vec(),
        KeyCode::F(2) => b"\x1bOQ".to_vec(),
        KeyCode::F(3) => b"\x1bOR".to_vec(),
        KeyCode::F(4) => b"\x1bOS".to_vec(),
        KeyCode::F(5) => b"\x1b[15~".to_vec(),
        KeyCode::F(6) => b"\x1b[17~".to_vec(),
        KeyCode::F(7) => b"\x1b[18~".to_vec(),
        KeyCode::F(8) => b"\x1b[19~".to_vec(),
        KeyCode::F(9) => b"\x1b[20~".to_vec(),
        KeyCode::F(10) => b"\x1b[21~".to_vec(),
        KeyCode::F(11) => b"\x1b[23~".to_vec(),
        KeyCode::F(12) => b"\x1b[24~".to_vec(),
        _ => return None,
    };
    Some(bytes)
}

fn encode_control_char(c: char) -> Option<u8> {
    match c {
        'a'..='z' => Some((c as u8) - b'a' + 1),
        'A'..='Z' => Some((c as u8) - b'A' + 1),
        ' ' | '@' => Some(0x00),
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        '^' => Some(0x1e),
        '_' => Some(0x1f),
        '?' => Some(0x7f),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyEventKind, KeyEventState};
    use rstest::rstest;

    fn key_event(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent { code, modifiers, kind: KeyEventKind::Press, state: KeyEventState::NONE }
    }

    #[rstest]
    #[case::char(key_event(KeyCode::Char('a'), KeyModifiers::empty()), b"a".to_vec())]
    #[case::utf8(
        key_event(KeyCode::Char('\u{00E9}'), KeyModifiers::empty()),
        "\u{00E9}".as_bytes().to_vec()
    )]
    #[case::enter(key_event(KeyCode::Enter, KeyModifiers::empty()), b"\r".to_vec())]
    #[case::tab(key_event(KeyCode::Tab, KeyModifiers::empty()), b"\t".to_vec())]
    #[case::esc(key_event(KeyCode::Esc, KeyModifiers::empty()), vec![0x1b])]
    #[case::arrow(key_event(KeyCode::Up, KeyModifiers::empty()), b"\x1b[A".to_vec())]
    #[case::f_key(key_event(KeyCode::F(5), KeyModifiers::empty()), b"\x1b[15~".to_vec())]
    #[case::ctrl(key_event(KeyCode::Char('c'), KeyModifiers::CONTROL), vec![0x03])]
    #[case::alt(key_event(KeyCode::Char('x'), KeyModifiers::ALT), b"\x1bx".to_vec())]
    #[case::alt_ctrl(key_event(KeyCode::Char('c'), KeyModifiers::ALT | KeyModifiers::CONTROL), vec![0x1b, 0x03])]
    fn encode_keys(#[case] event: KeyEvent, #[case] expected: Vec<u8>) {
        let encoded = encode_key_event(event).expect("encoding failed");
        assert_eq!(encoded, expected);
    }

    #[test]
    fn unsupported_key() {
        let encoded = encode_key_event(key_event(KeyCode::Null, KeyModifiers::empty()));
        assert!(encoded.is_none());
    }
}
