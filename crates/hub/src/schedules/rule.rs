use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use croner::Cron;

pub struct Rule {
    expression: String,
    cron: Cron,
}

impl Rule {
    pub fn parse(expression: &str) -> Result<Self> {
        let fields: Vec<_> = expression.split_whitespace().collect();
        ensure!(
            fields.len() == 5 && expression.len() <= 160,
            "give a five-field cron rule (minute, hour, day of month, month, day of week)"
        );
        let expression = fields.join(" ");
        let cron = expression
            .parse()
            .context("invalid cron rule; check the five field values")?;
        Ok(Self { expression, cron })
    }

    pub fn expression(&self) -> &str {
        &self.expression
    }

    pub fn next(&self, after: DateTime<Utc>, timezone: Tz) -> Result<DateTime<Tz>> {
        self.cron
            .find_next_occurrence(&after.with_timezone(&timezone), false)
            .context("the rule has no next run; check the dates in the cron rule")
    }

    pub fn preview(&self, after: DateTime<Utc>, timezone: Tz) -> Result<[DateTime<Tz>; 3]> {
        let first = self.next(after, timezone)?;
        let second = self.next(first.to_utc(), timezone)?;
        let third = self.next(second.to_utc(), timezone)?;
        Ok([first, second, third])
    }

    /// Describe single-value fields and wildcards. Lists, ranges and special dates use cron.
    pub fn french(&self) -> String {
        self.simple_french()
            .unwrap_or_else(|| self.expression.clone())
    }

    fn simple_french(&self) -> Option<String> {
        const MONTHS: [&str; 12] = [
            "janvier",
            "février",
            "mars",
            "avril",
            "mai",
            "juin",
            "juillet",
            "août",
            "septembre",
            "octobre",
            "novembre",
            "décembre",
        ];
        const DAYS: [&str; 7] = [
            "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
        ];
        let mut fields = self.expression.split(' ');
        let minute = number(fields.next()?)?;
        let hour = number(fields.next()?)?;
        let day = number(fields.next()?)?;
        let month = calendar_field(
            fields.next()?,
            &MONTHS,
            [
                "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
            ],
            1,
        )?;
        let weekday = calendar_field(
            fields.next()?,
            &DAYS,
            ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"],
            0,
        )?;

        let day = day.map(|day| match day {
            1 => "1er".to_owned(),
            day => day.to_string(),
        });
        let date = match (day, month, weekday) {
            (None, None, None) => "chaque jour".into(),
            (Some(day), None, None) => format!("le {day} de chaque mois"),
            (Some(day), Some(month), None) => format!("le {day} {month}"),
            (None, None, Some(weekday)) => format!("chaque {weekday}"),
            (None, Some(month), None) => format!("chaque jour en {month}"),
            (None, Some(month), Some(weekday)) => format!("chaque {weekday} en {month}"),
            (Some(_), _, Some(_)) => return None,
        };
        let time = match (hour, minute) {
            (None, None) => "chaque minute".into(),
            (None, Some(minute)) => format!("à la minute {minute:02} de chaque heure"),
            (Some(hour), None) => format!("chaque minute entre {hour} h et {hour} h 59"),
            (Some(hour), Some(minute)) => format!("à {hour} h {minute:02}"),
        };
        Some(format!("{date} {time}"))
    }
}

fn number(field: &str) -> Option<Option<usize>> {
    if field == "*" {
        return Some(None);
    }
    field.parse().ok().map(Some)
}

fn calendar_field<'a, const N: usize>(
    field: &str,
    names: &'a [&str; N],
    aliases: [&str; N],
    first: usize,
) -> Option<Option<&'a str>> {
    match number(field) {
        Some(None) => Some(None),
        Some(Some(index)) => names
            .get(if first == 0 && index == 7 {
                0
            } else {
                index.checked_sub(first)?
            })
            .copied()
            .map(Some),
        None => aliases
            .iter()
            .position(|alias| field.eq_ignore_ascii_case(alias))
            .map(|index| Some(names[index])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;
    use chrono_tz::Europe::Paris;

    #[test]
    fn checks_field_count_and_rejects_impossible_dates() {
        let now = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        assert!(Rule::parse("0 9 * *").is_err());
        assert!(Rule::parse("0 0 9 * * *").is_err());
        assert!(Rule::parse("0 25 * * *").is_err());
        assert!(Rule::parse("0 9 31 2 *").unwrap().next(now, Paris).is_err());
    }

    #[test]
    fn describes_simple_rules_in_french() {
        for (expression, description) in [
            ("0 9 3 * *", "le 3 de chaque mois à 9 h 00"),
            ("15 18 * JAN MON", "chaque lundi en janvier à 18 h 15"),
            ("0 13 3 2 *", "le 3 février à 13 h 00"),
            ("0 9 1 * *", "le 1er de chaque mois à 9 h 00"),
            ("0 9 1 1 *", "le 1er janvier à 9 h 00"),
            ("15 * * * *", "chaque jour à la minute 15 de chaque heure"),
            ("0 12 * * 7", "chaque dimanche à 12 h 00"),
            ("*/15 13 * * *", "*/15 13 * * *"),
            ("30 6 1 * FRI", "30 6 1 * FRI"),
        ] {
            assert_eq!(Rule::parse(expression).unwrap().french(), description);
        }
    }

    #[test]
    fn previews_local_times_across_clock_changes() {
        let rule = Rule::parse("0 9 * * *").unwrap();
        for (month, day, hours) in [(3, 27, [8, 7, 7]), (10, 23, [7, 8, 8])] {
            let now = Utc.with_ymd_and_hms(2026, month, day, 12, 0, 0).unwrap();
            let runs = rule.preview(now, Paris).unwrap();
            for (index, time) in runs.into_iter().enumerate() {
                let utc = now + chrono::Days::new(index as u64 + 1);
                assert_eq!(
                    time.to_utc(),
                    utc.with_time(chrono::NaiveTime::from_hms_opt(hours[index], 0, 0).unwrap())
                        .unwrap()
                );
            }
        }
    }
}
