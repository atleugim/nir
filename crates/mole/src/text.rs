//! Reading the text `mo` prints: without terminal escapes, and with its sizes as bytes.

/// `text` without ANSI escape sequences or carriage returns.
pub fn plain(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let mut chars = text.chars().peekable();
  while let Some(char) = chars.next() {
    match char {
      '\u{1b}' => match chars.next() {
        // A control sequence ends at its first letter or symbol from `@` to `~`.
        Some('[') => {
          for next in chars.by_ref() {
            if ('@'..='~').contains(&next) {
              break;
            }
          }
        }
        // An operating system command ends at a bell or at `ESC \`.
        Some(']') => {
          while let Some(next) = chars.next() {
            if next == '\u{7}' {
              break;
            }
            if next == '\u{1b}' {
              chars.next();
              break;
            }
          }
        }
        _ => {}
      },
      '\r' => {}
      other => out.push(other),
    }
  }
  out
}

/// The bytes in one of Mole's sizes, such as `54.7MB`. A trailing `+` marks a lower bound and is
/// ignored.
pub fn parse_size(text: &str) -> Option<u64> {
  let text = text.trim().trim_end_matches('+');
  let unit_at = text.find(|char: char| char.is_ascii_alphabetic())?;
  let (number, unit) = text.split_at(unit_at);
  let scale = match unit {
    "B" => 1.0,
    "KB" => 1e3,
    "MB" => 1e6,
    "GB" => 1e9,
    "TB" => 1e12,
    _ => return None,
  };
  let number: f64 = number.trim().parse().ok()?;
  (number >= 0.0).then_some((number * scale) as u64)
}

/// `bytes` the way Mole writes them, so a sum reads like the sizes it adds up.
pub fn format_size(bytes: u64) -> String {
  let value = bytes as f64;
  match bytes {
    0..1_000 => format!("{bytes}B"),
    1_000..1_000_000 => format!("{:.0}KB", value / 1e3),
    1_000_000..1_000_000_000 => format!("{:.1}MB", value / 1e6),
    _ => format!("{:.2}GB", value / 1e9),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn escapes_are_removed() {
    assert_eq!(plain("\u{1b}[2J\u{1b}[H\u{1b}[0;32mok\u{1b}[0m\r"), "ok");
    assert_eq!(plain("\u{1b}]7501;state=done:app=mole\u{1b}\\ok"), "ok");
  }

  #[test]
  fn sizes_are_read_and_written_alike() {
    assert_eq!(parse_size("54.7MB"), Some(54_700_000));
    assert_eq!(parse_size("61.5MB+"), Some(61_500_000));
    assert_eq!(parse_size("0B"), Some(0));
    assert_eq!(parse_size("size unknown"), None);
    assert_eq!(parse_size("N/A"), None);
    assert_eq!(format_size(1_150_000_000), "1.15GB");
    assert_eq!(format_size(54_700_000), "54.7MB");
  }
}
