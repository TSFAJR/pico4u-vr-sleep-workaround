//! Read the saved setting for the internal display, not its transient output.
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reading {
    pub value: f64,
    pub display: String,
}

pub fn parse(dump: &str) -> Result<Reading, String> {
    let mut displays = Vec::new();
    for part in dump.split("DisplayViewport{").skip(1) {
        let block = part.split('}').next().unwrap_or("");
        let fields: Vec<_> = block.split(", ").collect();
        if fields.contains(&"type=INTERNAL") && fields.contains(&"displayId=0") {
            let id = fields
                .iter()
                .find_map(|s| {
                    s.strip_prefix("uniqueId='")
                        .and_then(|s| s.strip_suffix("'"))
                })
                .filter(|s| s.starts_with("local:"))
                .ok_or("Internal display identity missing")?;
            displays.push(id.to_string());
        }
    }
    if displays.len() != 1 {
        return Err("Internal display 0 is missing or ambiguous".into());
    }
    let mut values = Vec::new();
    for block in dump.split("DisplayBrightnessController:").skip(1) {
        let lines: Vec<_> = block
            .lines()
            .skip(1)
            .take_while(|l| l.is_empty() || l.starts_with(char::is_whitespace))
            .collect();
        let ids: Vec<_> = lines
            .iter()
            .filter_map(|l| l.trim().strip_prefix("mDisplayId="))
            .collect();
        if ids.len() != 1 {
            return Err("Brightness controller identity is ambiguous".into());
        }
        if ids[0].trim_start_matches(':').trim() != "0" {
            continue;
        }
        for line in lines {
            if let Some(value) = line.trim().strip_prefix("mCurrentScreenBrightness=") {
                let value: f64 = value.parse().map_err(|_| "Invalid saved brightness")?;
                if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                    return Err("Saved brightness outside 0–1".into());
                }
                values.push(value);
            }
        }
    }
    if values.len() != 1 {
        return Err("Saved brightness is missing or ambiguous".into());
    }
    Ok(Reading {
        value: values[0],
        display: displays.remove(0),
    })
}

pub async fn read<F: Future<Output = Result<String, String>>>(
    request: F,
) -> Result<Reading, String> {
    let dump = tokio::time::timeout(Duration::from_secs(2), request)
        .await
        .map_err(|_| "Brightness read timed out after 2 seconds")??;
    parse(&dump)
}

pub fn matches(reading: &Reading, target: f64, display: Option<&str>) -> bool {
    display.is_none_or(|id| id == reading.display)
        && (reading.value - target).abs() <= 0.01 + f64::EPSILON
}

/// Verify the saved setting (including automatic mode), never transient panel output.
pub async fn verify<F, Fut>(
    target: f64,
    display: Option<&str>,
    mode: Option<u32>,
    mut read: F,
) -> Result<(), String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<(Reading, Option<u32>), String>>,
{
    let mut error = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        match read().await {
            Ok((r, actual_mode))
                if matches(&r, target, display) && mode.is_none_or(|m| actual_mode == Some(m)) =>
            {
                return Ok(());
            }
            Ok((r, actual_mode)) => {
                error = format!(
                    "Backlight verification mismatch: target={target}, read={}, expected_mode={mode:?}, actual_mode={actual_mode:?}",
                    r.value
                )
            }
            Err(e) => error = e,
        }
    }
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pico_firmware_dump_reads_internal_saved_setting() {
        let r = parse(include_str!("testdata/pico-display-brightness.txt")).unwrap();
        assert_eq!(r.value, 0.0);
        assert_eq!(r.display, "local:123");
    }
    fn dump(value: &str) -> String {
        format!(
            "mViewports=[DisplayViewport{{type=INTERNAL, displayId=0, uniqueId='local:123'}}]\nDisplayBrightnessController:\n  mDisplayId=: 2\n  mCurrentScreenBrightness=0.9\nOther:\nDisplayBrightnessController:\n  mDisplayId=: 0\n  mScreenBrightnessDefault=0.6\n  mCurrentScreenBrightness={value}\nOther:\n  mScreenBrightness=0.0\n"
        )
    }
    #[test]
    fn saved_setting_not_output_or_virtual_display() {
        for value in [0.0, 0.12345678, 1.0] {
            let reading = parse(&dump(&value.to_string())).unwrap();
            assert_eq!(reading.value, value);
            assert_eq!(reading.display, "local:123");
        }
    }
    #[test]
    fn rejects_invalid_missing_and_ambiguous_fields() {
        for value in ["NaN", "Infinity", "-1", "1.1", ""] {
            assert!(parse(&dump(value)).is_err());
        }
        assert!(parse(&dump("0.4").replace("mCurrentScreenBrightness=0.4", "")).is_err());
        assert!(
            parse(&dump("0.4").replace(
                "mCurrentScreenBrightness=0.4",
                "mCurrentScreenBrightness=0.4\n  mCurrentScreenBrightness=0.5"
            ))
            .is_err()
        );
        assert!(parse(&dump("0.4").replace("type=INTERNAL", "type=VIRTUAL")).is_err());
    }
    #[test]
    fn verification_checks_setting_and_display() {
        let r = parse(&dump("0.41")).unwrap();
        assert!(matches(&r, 0.4, Some("local:123")));
        assert!(!matches(&r, 0.3, None));
        assert!(!matches(&r, 0.41, Some("local:456")));
    }
    #[tokio::test]
    async fn verification_retries_without_writes_and_checks_auto_mode() {
        let mut count = 0;
        verify(0.4, Some("local:123"), Some(1), || {
            count += 1;
            let value = if count < 3 { 0.1 } else { 0.4 };
            async move {
                Ok((
                    Reading {
                        value,
                        display: "local:123".into(),
                    },
                    Some(1),
                ))
            }
        })
        .await
        .unwrap();
        assert_eq!(count, 3);
        let mut count = 0;
        assert!(
            verify(0.4, None, Some(1), || {
                count += 1;
                async {
                    Ok((
                        Reading {
                            value: 0.4,
                            display: "local:123".into(),
                        },
                        Some(0),
                    ))
                }
            })
            .await
            .is_err()
        );
        assert_eq!(count, 3);
        assert!(
            verify(0.4, None, None, || async { Err("offline".into()) })
                .await
                .is_err()
        );
    }
    #[tokio::test]
    async fn timeout_and_transport_failure() {
        assert!(
            read(std::future::pending())
                .await
                .unwrap_err()
                .contains("timed out")
        );
        assert_eq!(
            read(async { Err("offline".into()) }).await.unwrap_err(),
            "offline"
        );
    }
}
