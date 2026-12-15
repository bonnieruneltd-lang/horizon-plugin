//! Repeat/median aggregation for `horizon-bench`.
//!
//! A single printed run is an anecdote. `--repeat N` re-executes the selected
//! workload in `N` independent child processes (serial, same binary, same
//! session) and folds their output with [`aggregate`]: one median line per
//! metric in the same shape the workload printed, followed by a `spread/N` line
//! carrying the min–max of that line's numeric tokens, in order.
//! `--aggregate <file…>` folds saved run output the same way.
//!
//! Nothing here changes what a workload measures; it only reads the numbers the
//! workload printed back. If a token cannot be compared across runs (its unit
//! changed, or the line is missing from a run) it is left at the first run's
//! value and marked, never silently averaged.

use std::collections::BTreeMap;

/// One numeric token found in a printed benchmark line.
#[derive(Clone, Debug)]
struct Number {
    /// Byte range of the token inside the line.
    start: usize,
    end: usize,
    value: f64,
    /// Decimal places the workload printed, reused for the median and spread.
    decimals: usize,
    /// Alphabetic suffix glued to the number (e.g. `ms` in `28.38ms`).
    unit: String,
}

#[derive(Clone, Debug)]
struct ParsedLine {
    text: String,
    /// The line with every numeric token replaced by `#`, used to line up
    /// metrics across runs without trusting line positions.
    skeleton: String,
    numbers: Vec<Number>,
}

/// Split a printed line into its numeric tokens and a unit-free skeleton.
///
/// Tokens glued to hex letters are deliberately not treated as numbers, so a
/// `sha1 3a2a908f0341` field stays opaque text instead of being "averaged".
fn parse_line(text: &str) -> ParsedLine {
    let bytes = text.as_bytes();
    let mut numbers = Vec::new();
    let mut skeleton = String::with_capacity(text.len());
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() {
            skeleton.push(bytes[index] as char);
            index += 1;
            continue;
        }
        let start = index;
        let mut end = index;
        while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
            end += 1;
        }
        while end > start && bytes[end - 1] == b'.' {
            end -= 1;
        }
        let candidate = &text[start..end];
        // A leading-zero run (`000` in `1,000`) is punctuation, not a metric:
        // re-formatting it through f64 would turn `1,000` into `1,0`.
        let leading_zero = candidate.len() > 1
            && candidate.starts_with('0')
            && !candidate.starts_with("0.")
            && candidate.bytes().all(|byte| byte.is_ascii_digit());
        let hex_letter =
            |byte: Option<&u8>| byte.is_some_and(|b| b.is_ascii_hexdigit() && !b.is_ascii_digit());
        let value = candidate
            .parse::<f64>()
            .ok()
            .filter(|_| !leading_zero)
            .filter(|_| !hex_letter(start.checked_sub(1).map(|i| &bytes[i])))
            .filter(|_| !hex_letter(bytes.get(end)));
        match value {
            Some(value) => {
                let mut unit_end = end;
                while unit_end < bytes.len() && bytes[unit_end].is_ascii_alphabetic() {
                    unit_end += 1;
                }
                numbers.push(Number {
                    start,
                    end,
                    value,
                    decimals: candidate
                        .split_once('.')
                        .map_or(0, |(_, fraction)| fraction.len()),
                    unit: text[end..unit_end].to_string(),
                });
                // The glued unit is part of the token, not of the line's words:
                // a Duration that printed `913.16ms` in one run and `1.01s` in
                // another is the same metric with a different unit, and the
                // aggregation marks that rather than splitting the line in two.
                skeleton.push('#');
                index = unit_end;
                continue;
            }
            None => skeleton.push_str(candidate),
        }
        index = end;
    }
    ParsedLine {
        text: text.to_string(),
        skeleton: compact_skeleton(&skeleton),
        numbers,
    }
}

/// Strip whitespace from a skeleton.
///
/// The workloads right-align numbers (`{:.2}` inside a fixed field) and the
/// `Duration` Debug format pads differently per unit, so the padding around a
/// number is not part of the metric's identity. Keying on words, punctuation and
/// token positions only folds `steps/   1.01s` together with `steps/859.94ms`;
/// the unit itself is then compared per token and marked if it moved.
fn compact_skeleton(skeleton: &str) -> String {
    skeleton
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

/// Median of a sample. Even-sized samples average the two middle values.
fn median(samples: &[f64]) -> f64 {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    if sorted.len() % 2 == 0 {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    } else {
        sorted[middle]
    }
}

/// Map every `(skeleton, occurrence)` pair in a run to its line index, so runs
/// are matched by what they printed rather than by line number.
fn line_keys(lines: &[ParsedLine]) -> BTreeMap<(String, usize), usize> {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    let mut keys = BTreeMap::new();
    for (index, line) in lines.iter().enumerate() {
        let occurrence = seen.entry(line.skeleton.as_str()).or_insert(0);
        keys.insert((line.skeleton.clone(), *occurrence), index);
        *occurrence += 1;
    }
    keys
}

/// Fold the captured stdout of several runs into median + spread lines.
///
/// The first run defines the order of metrics and the printed shape; later runs
/// contribute samples. Every metric line is emitted as:
///
/// ```text
/// nbt            : encode    12.24 us/op  decode    26.00 us/op
///   spread/5: 11.80–12.90, 25.10–26.90
/// ```
///
/// The `spread` line lists `min–max` for the metric line's numeric tokens in
/// order, using the same decimal places. A token whose unit or presence changed
/// between runs keeps the first run's value and is marked `*`; that is a gap,
/// not a number.
pub fn aggregate(runs: &[String]) -> String {
    let parsed: Vec<Vec<ParsedLine>> = runs
        .iter()
        .map(|run| {
            run.lines()
                .map(str::trim_end)
                .filter(|line| !line.is_empty() && !line.trim_start().starts_with('#'))
                .map(parse_line)
                .collect()
        })
        .collect();
    if parsed.is_empty() {
        return "# aggregate: no runs supplied\n".to_string();
    }
    let keys: Vec<BTreeMap<(String, usize), usize>> =
        parsed.iter().map(|run| line_keys(run)).collect();
    let mut output = String::new();
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for line in &parsed[0] {
        let occurrence = seen.entry(line.skeleton.as_str()).or_insert(0);
        let key = (line.skeleton.clone(), *occurrence);
        *occurrence += 1;

        let mut samples: Vec<&ParsedLine> = Vec::new();
        for (run_index, map) in keys.iter().enumerate() {
            if let Some(line_index) = map.get(&key) {
                samples.push(&parsed[run_index][*line_index]);
            }
        }

        if line.numbers.is_empty() {
            output.push_str(&line.text);
            output.push('\n');
            continue;
        }

        let comparable = samples
            .iter()
            .all(|sample| sample.numbers.len() == line.numbers.len());
        if !comparable {
            output.push_str(&line.text);
            output.push_str("   [* tokens differ across runs; not comparable]\n");
            continue;
        }

        let mut medians = Vec::with_capacity(line.numbers.len());
        let mut spread = Vec::with_capacity(line.numbers.len());
        let mut flagged = false;
        let mut varying = false;
        for (token_index, token) in line.numbers.iter().enumerate() {
            let same_unit = samples
                .iter()
                .all(|sample| sample.numbers[token_index].unit == token.unit);
            if !same_unit {
                // `1.01s` and `913.16ms` are the same instant in different
                // units. Averaging them would be a fabricated number, so keep
                // the first run's value and mark it not comparable.
                flagged = true;
                medians.push(token.value);
                spread.push(format!("{:.*}{}*", token.decimals, token.value, token.unit));
                continue;
            }
            let values: Vec<f64> = samples
                .iter()
                .map(|sample| sample.numbers[token_index].value)
                .collect();
            let mut sorted = values.clone();
            sorted.sort_by(f64::total_cmp);
            medians.push(median(&values));
            varying |= sorted[0] != sorted[sorted.len() - 1];
            spread.push(format!(
                "{:.*}–{:.*}",
                token.decimals,
                sorted[0],
                token.decimals,
                sorted[sorted.len() - 1]
            ));
        }

        let mut median_line = line.text.clone();
        for (token_index, value) in medians.iter().enumerate().rev() {
            let token = &line.numbers[token_index];
            let original = &line.text[token.start..token.end];
            let unchanged = samples.iter().all(|sample| {
                let other = &sample.numbers[token_index];
                &sample.text[other.start..other.end] == original
            });
            if unchanged {
                // The token never moved: keep the workload's exact text rather
                // than round-tripping it through f64 formatting.
                continue;
            }
            median_line.replace_range(
                token.start..token.end,
                &format!("{:.*}", token.decimals, value),
            );
        }
        output.push_str(&median_line);
        output.push('\n');
        if !varying && !flagged && samples.len() == runs.len() {
            // Nothing moved between runs: a `spread/5: 5–5` line is noise.
            continue;
        }
        let missing = if samples.len() == runs.len() {
            String::new()
        } else {
            format!("   [present in {}/{} runs]", samples.len(), runs.len())
        };
        output.push_str(&format!(
            "{:>15}: {}{}{}\n",
            format!("spread/{}", samples.len()),
            spread.join(", "),
            if flagged {
                "   [* unit changed across runs]"
            } else {
                ""
            },
            missing
        ));
    }
    output
}

#[cfg(test)]
mod tests {
    use super::{aggregate, median, parse_line};

    #[test]
    fn median_handles_odd_and_even_samples() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), 2.5);
        assert_eq!(median(&[7.0]), 7.0);
    }

    #[test]
    fn parse_line_reads_metrics_but_not_hashes() {
        let parsed = parse_line("nbt            : encode    12.24 us/op  decode    26.00 us/op");
        assert_eq!(parsed.numbers.len(), 2);
        assert_eq!(parsed.numbers[0].value, 12.24);
        assert_eq!(parsed.numbers[0].decimals, 2);
        assert_eq!(parsed.numbers[1].value, 26.0);

        let hash =
            parse_line("pack build     :     2.37 ms/build,    117.1 KiB, sha1 3a2a908f0341");
        assert_eq!(hash.numbers.len(), 2);
        assert!(hash.skeleton.contains("3a2a908f0341"));
    }

    #[test]
    fn aggregate_reports_median_and_spread_per_token() {
        let runs = vec![
            "Horizon phase 0 benchmarks\n\nnbt : encode 10.00 us/op\n".to_string(),
            "Horizon phase 0 benchmarks\n\nnbt : encode 12.00 us/op\n".to_string(),
            "Horizon phase 0 benchmarks\n\nnbt : encode 14.00 us/op\n".to_string(),
        ];
        let folded = aggregate(&runs);
        assert!(folded.contains("Horizon phase 0 benchmarks"));
        assert!(folded.contains("nbt : encode 12.00 us/op"), "{folded}");
        assert!(folded.contains("spread/3"), "{folded}");
        assert!(folded.contains("10.00–14.00"), "{folded}");
    }

    #[test]
    fn aggregate_folds_a_metric_whose_padding_moved() {
        let runs = vec![
            "voice routing  :  1012.32 k frames/s, max 0.166 ms\n".to_string(),
            "voice routing  :   959.82 k frames/s, max 0.162 ms\n".to_string(),
            "voice routing  :   841.34 k frames/s, max 0.137 ms\n".to_string(),
        ];
        let folded = aggregate(&runs);
        assert!(!folded.contains("present in"), "{folded}");
        assert!(folded.contains("spread/3"), "{folded}");
        assert!(folded.contains("841.34–1012.32"), "{folded}");
    }

    #[test]
    fn aggregate_marks_a_token_that_changed_units() {
        let runs = vec![
            "1024 observers  : fast 1241400 steps/460.45ms, ref 12672600 steps/859.94ms\n"
                .to_string(),
            "1024 observers  : fast 1241400 steps/483.12ms, ref 12672600 steps/913.16ms\n"
                .to_string(),
            "1024 observers  : fast 1241400 steps/484.53ms, ref 12672600 steps/   1.01s\n"
                .to_string(),
        ];
        let folded = aggregate(&runs);
        assert!(!folded.contains("present in"), "{folded}");
        assert!(folded.contains("spread/3"), "{folded}");
        assert!(folded.contains('*'), "{folded}");
        // The ms/s token keeps the first run's value instead of averaging units.
        assert!(folded.contains("859.94ms*"), "{folded}");
        // Tokens with a stable unit still fold across all three runs.
        assert!(folded.contains("460.45–484.53"), "{folded}");
    }

    #[test]
    fn aggregate_keeps_thousands_separators_intact() {
        let runs = vec![
            "network link   :     0.84 us/chest (1,000 chests)\n".to_string(),
            "network link   :     0.77 us/chest (1,000 chests)\n".to_string(),
        ];
        let folded = aggregate(&runs);
        assert!(folded.contains("1,000 chests"), "{folded}");
        assert!(!folded.contains("1,0 chests"), "{folded}");
        assert!(folded.contains("0.77–0.84"), "{folded}");
    }

    #[test]
    fn aggregate_omits_spread_for_a_line_that_did_not_move() {
        let runs = vec![
            "phase 0 benchmarks\ncounts : 1000000 commands, 5 hotspots\n".to_string(),
            "phase 0 benchmarks\ncounts : 1000000 commands, 5 hotspots\n".to_string(),
        ];
        let folded = aggregate(&runs);
        assert!(!folded.contains("spread/2"), "{folded}");
    }

    #[test]
    fn aggregate_keeps_a_metric_missing_from_one_run_visible() {
        let runs = vec![
            "opus           :    77.83 us/encode\n".to_string(),
            "opus           : libopus unavailable on this host\n".to_string(),
        ];
        let folded = aggregate(&runs);
        assert!(folded.contains("77.83"), "{folded}");
        assert!(folded.contains("spread/1"), "{folded}");
        assert!(folded.contains("present in 1/2 runs"), "{folded}");
    }
}
