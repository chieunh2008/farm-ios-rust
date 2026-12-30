use anyhow::{anyhow, Result};
use chrono::{DateTime, Datelike, Duration, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;

use crate::types::ScheduleTiming;

fn parse_hhmm(local_time: &str) -> Result<NaiveTime> {
    let parts: Vec<&str> = local_time.trim().split(':').collect();
    if parts.len() != 2 {
        return Err(anyhow!("Giờ chạy phải có định dạng HH:MM (ví dụ 09:00)"));
    }
    let h: u32 = parts[0]
        .parse()
        .map_err(|_| anyhow!("Giờ không hợp lệ trong '{}'", local_time))?;
    let m: u32 = parts[1]
        .parse()
        .map_err(|_| anyhow!("Phút không hợp lệ trong '{}'", local_time))?;
    NaiveTime::from_hms_opt(h, m, 0)
        .ok_or_else(|| anyhow!("Giờ chạy '{}' không hợp lệ (00:00 - 23:59)", local_time))
}

fn parse_tz(tz_name: &str) -> Result<Tz> {
    tz_name
        .trim()
        .parse::<Tz>()
        .map_err(|_| anyhow!("Múi giờ '{}' không hợp lệ (ví dụ: Asia/Ho_Chi_Minh)", tz_name))
}

/// Kiểm tra tính hợp lệ của lịch trình trước khi lưu.
pub fn validate_timing(timing: &ScheduleTiming, now: DateTime<Utc>) -> Result<()> {
    match timing {
        ScheduleTiming::Now => Ok(()),
        ScheduleTiming::Once { run_at } => {
            let parsed = DateTime::parse_from_rfc3339(run_at)
                .map_err(|_| anyhow!("Thời điểm chạy một lần phải đúng định dạng ISO 8601"))?
                .with_timezone(&Utc);
            if parsed < now - Duration::seconds(60) {
                return Err(anyhow!("Thời điểm hẹn giờ không được nằm trong quá khứ"));
            }
            Ok(())
        }
        ScheduleTiming::Daily {
            local_time,
            timezone,
        } => {
            parse_hhmm(local_time)?;
            parse_tz(timezone)?;
            Ok(())
        }
        ScheduleTiming::Weekly {
            local_time,
            timezone,
            weekdays,
        } => {
            parse_hhmm(local_time)?;
            parse_tz(timezone)?;
            if weekdays.is_empty() || weekdays.iter().any(|&d| d > 6) {
                return Err(anyhow!(
                    "Lịch hàng tuần cần chọn ít nhất 1 thứ trong tuần (0 = Chủ nhật .. 6 = Thứ bảy)"
                ));
            }
            Ok(())
        }
    }
}

/// Tính thời điểm chạy đầu tiên.
pub fn initial_run_at(timing: &ScheduleTiming, now: DateTime<Utc>) -> Result<DateTime<Utc>> {
    match timing {
        ScheduleTiming::Now => Ok(now),
        ScheduleTiming::Once { run_at } => Ok(DateTime::parse_from_rfc3339(run_at)?.with_timezone(&Utc)),
        ScheduleTiming::Daily {
            local_time,
            timezone,
        } => next_recurring_after(
            parse_hhmm(local_time)?,
            parse_tz(timezone)?,
            &[0, 1, 2, 3, 4, 5, 6],
            now - Duration::seconds(1),
        ),
        ScheduleTiming::Weekly {
            local_time,
            timezone,
            weekdays,
        } => next_recurring_after(
            parse_hhmm(local_time)?,
            parse_tz(timezone)?,
            weekdays,
            now - Duration::seconds(1),
        ),
    }
}

/// Khi lịch đã đến hạn, trả về `(thời điểm thực thi, thời điểm chạy kế tiếp nếu lặp lại)`.
pub fn latest_due_occurrence(
    timing: &ScheduleTiming,
    stored_next_run_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<Option<(DateTime<Utc>, Option<DateTime<Utc>>)>> {
    if stored_next_run_at > now {
        return Ok(None);
    }
    match timing {
        ScheduleTiming::Now | ScheduleTiming::Once { .. } => Ok(Some((stored_next_run_at, None))),
        ScheduleTiming::Daily {
            local_time,
            timezone,
        } => {
            let next = next_recurring_after(
                parse_hhmm(local_time)?,
                parse_tz(timezone)?,
                &[0, 1, 2, 3, 4, 5, 6],
                now,
            )?;
            Ok(Some((stored_next_run_at, Some(next))))
        }
        ScheduleTiming::Weekly {
            local_time,
            timezone,
            weekdays,
        } => {
            let next = next_recurring_after(
                parse_hhmm(local_time)?,
                parse_tz(timezone)?,
                weekdays,
                now,
            )?;
            Ok(Some((stored_next_run_at, Some(next))))
        }
    }
}

fn next_recurring_after(
    time: NaiveTime,
    tz: Tz,
    weekdays: &[u8],
    after_utc: DateTime<Utc>,
) -> Result<DateTime<Utc>> {
    let local_after = after_utc.with_timezone(&tz);
    let mut date = local_after.date_naive();

    for _ in 0..14 {
        let wd = date.weekday().num_days_from_sunday() as u8;
        if weekdays.contains(&wd) {
            let naive_dt = date.and_time(time);
            if let Some(candidate_local) = tz.from_local_datetime(&naive_dt).earliest() {
                let candidate_utc = candidate_local.with_timezone(&Utc);
                if candidate_utc > after_utc {
                    return Ok(candidate_utc);
                }
            }
        }
        date = date
            .succ_opt()
            .ok_or_else(|| anyhow!("Lỗi tính ngày tiếp theo"))?;
    }
    Err(anyhow!("Không tìm thấy lịch chạy tiếp theo hợp lệ"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_and_weekly_recurrence_computes_future_time() {
        let now = DateTime::parse_from_rfc3339("2026-12-30T05:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let daily = ScheduleTiming::Daily {
            local_time: "09:00".into(),
            timezone: "Asia/Ho_Chi_Minh".into(),
        };
        assert!(validate_timing(&daily, now).is_ok());
        let first = initial_run_at(&daily, now).unwrap();
        assert!(first > now);

        let weekly = ScheduleTiming::Weekly {
            local_time: "14:30".into(),
            timezone: "Asia/Ho_Chi_Minh".into(),
            weekdays: vec![1, 3, 5],
        };
        assert!(validate_timing(&weekly, now).is_ok());
        let next = initial_run_at(&weekly, now).unwrap();
        assert!(next > now);
    }
}
