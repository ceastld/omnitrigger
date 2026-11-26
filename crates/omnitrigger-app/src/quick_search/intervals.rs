use std::cmp::Ordering;

use num_bigint::BigInt;
use num_rational::BigRational;

use super::{
    calculator::normalize,
    csv_tools::append_bounded_csv_row,
    fraction::{calculate_fraction, ensure_exact_size, FractionError},
    operators::split_top_level_commas,
};

const MAX_INTERVALS: usize = 32;
const EMPTY_SET: &str = "∅";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IntervalError {
    Incomplete,
    Operation,
    Count,
    TwoGroups,
    PointAndIntervals,
    Notation,
    Reversed,
    ReportTooLarge,
    Evaluation(FractionError),
}

impl IntervalError {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Incomplete | Self::Operation => {
                "输入交集、合并、差集、对称差、长度或包含，例如 交集 [1/2,3); (2,5]"
            }
            Self::Count => "最多填写 32 个区间，用分号或换行分开",
            Self::TwoGroups => "用 @ 分开两组区间，例如 [0,3]; [8,9] @ [2,5]",
            Self::PointAndIntervals => "先填写要检查的数，再加 @ 和区间，例如 1/2 @ [0,1); (2,4]",
            Self::Notation => "用方括号包含端点，用圆括号排除端点，两个端点用逗号分开",
            Self::Reversed => "区间的左端点须小于或等于右端点",
            Self::ReportTooLarge => "区间报告超过 1 MiB，请缩小范围",
            Self::Evaluation(FractionError::Invalid | FractionError::Incomplete) => {
                "端点须为整数、有限小数、分数或精确算式"
            }
            Self::Evaluation(error) => error.message(),
        }
    }
}

enum IntervalOperation {
    Intersection,
    Union,
    Difference,
    SymmetricDifference,
    Length,
}

#[derive(Clone)]
struct Endpoint {
    value: BigRational,
    included: bool,
}

#[derive(Clone)]
struct Interval {
    start: Endpoint,
    end: Endpoint,
}

impl Interval {
    fn is_nonempty(&self) -> bool {
        match self.start.value.cmp(&self.end.value) {
            Ordering::Less => true,
            Ordering::Equal => self.start.included && self.end.included,
            Ordering::Greater => false,
        }
    }

    fn notation(&self) -> String {
        let left = if self.start.included { '[' } else { '(' };
        let right = if self.end.included { ']' } else { ')' };
        format!("{left}{},{}{right}", self.start.value, self.end.value)
    }
}

fn is_center_radius_command(operation: &str) -> bool {
    operation.eq_ignore_ascii_case("中心半径CSV")
        || operation.eq_ignore_ascii_case("center-radius-csv")
}

pub(super) fn is_interval_report(query: &str) -> bool {
    normalize(query)
        .split_whitespace()
        .next()
        .is_some_and(is_center_radius_command)
}

pub(super) fn calculate_intervals(query: &str) -> Result<String, IntervalError> {
    let normalized = normalize(query);
    let input = normalized.trim();
    let (operation, arguments) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
    if is_center_radius_command(operation) {
        return center_radius_csv(arguments);
    }
    let operation = match operation.to_ascii_lowercase().as_str() {
        "交集" | "intersect" => IntervalOperation::Intersection,
        "合并" | "并集" | "union" => IntervalOperation::Union,
        "差集" | "difference" => IntervalOperation::Difference,
        "对称差" | "对称差集" | "symmetric-difference" => {
            IntervalOperation::SymmetricDifference
        }
        "长度" | "总长度" | "length" | "total-length" => IntervalOperation::Length,
        "包含" | "contains" => return contains_point(arguments),
        "" => return Err(IntervalError::Incomplete),
        _ => return Err(IntervalError::Operation),
    };
    let arguments = arguments.trim();
    if arguments.is_empty() {
        return Err(IntervalError::Incomplete);
    }
    let (intervals, other) = if matches!(operation, IntervalOperation::SymmetricDifference) {
        let (left, right) = arguments.split_once('@').ok_or(IntervalError::TwoGroups)?;
        if left.trim().is_empty() || right.trim().is_empty() {
            return Err(IntervalError::TwoGroups);
        }
        let left = parse_interval_list(left, MAX_INTERVALS)?;
        let right = parse_interval_list(right, MAX_INTERVALS - left.len())?;
        (left, right)
    } else {
        (parse_interval_list(arguments, MAX_INTERVALS)?, Vec::new())
    };
    let result = match operation {
        IntervalOperation::Intersection => intersect_intervals(intervals).into_iter().collect(),
        IntervalOperation::Union => merge_intervals(intervals.into_iter().flatten().collect()),
        IntervalOperation::Difference => subtract_intervals(&intervals),
        IntervalOperation::SymmetricDifference => symmetric_difference(intervals, other),
        IntervalOperation::Length => {
            return union_length(merge_intervals(intervals.into_iter().flatten().collect()));
        }
    };
    if result.is_empty() {
        return Ok(EMPTY_SET.to_owned());
    }
    Ok(result
        .iter()
        .map(Interval::notation)
        .collect::<Vec<_>>()
        .join("\n"))
}

fn center_radius_csv(input: &str) -> Result<String, IntervalError> {
    if input.trim().is_empty() {
        return Err(IntervalError::Incomplete);
    }
    let mut csv = String::from("区间,中心,半径,宽度");
    let intervals = parse_interval_list(input, MAX_INTERVALS)?;
    for interval in intervals.into_iter().flatten() {
        let width = &interval.end.value - &interval.start.value;
        let radius = &width / BigInt::from(2);
        let center = &interval.start.value + &radius;
        for measure in [&center, &radius, &width] {
            ensure_exact_size(measure).map_err(IntervalError::Evaluation)?;
        }
        let fields = [
            interval.notation(),
            center.to_string(),
            radius.to_string(),
            width.to_string(),
        ];
        append_bounded_csv_row(
            &mut csv,
            fields.iter().map(String::as_str),
            IntervalError::ReportTooLarge,
        )?;
    }
    Ok(csv)
}

fn contains_point(input: &str) -> Result<String, IntervalError> {
    let (point, ranges) = input
        .split_once('@')
        .ok_or(IntervalError::PointAndIntervals)?;
    if point.trim().is_empty() || ranges.trim().is_empty() {
        return Err(IntervalError::PointAndIntervals);
    }
    let point = calculate_fraction(point).map_err(IntervalError::Evaluation)?;
    let ranges = parse_interval_list(ranges, MAX_INTERVALS)?;
    let contains = ranges.into_iter().flatten().any(|interval| {
        let start = point.cmp(&interval.start.value);
        let end = point.cmp(&interval.end.value);
        let after_start =
            start == Ordering::Greater || (start == Ordering::Equal && interval.start.included);
        let before_end = end == Ordering::Less || (end == Ordering::Equal && interval.end.included);
        after_start && before_end
    });
    Ok(if contains {
        "属于给定区间".to_owned()
    } else {
        "不属于给定区间".to_owned()
    })
}

fn parse_interval_list(input: &str, limit: usize) -> Result<Vec<Option<Interval>>, IntervalError> {
    let parts: Vec<_> = input.trim().split([';', '\n']).take(limit + 1).collect();
    if parts.len() > limit {
        return Err(IntervalError::Count);
    }
    parts.into_iter().map(parse_interval).collect()
}

fn parse_interval(input: &str) -> Result<Option<Interval>, IntervalError> {
    let input = input.trim();
    if input == EMPTY_SET {
        return Ok(None);
    }
    let left = match input.as_bytes().first() {
        Some(b'[') => true,
        Some(b'(') => false,
        _ => return Err(IntervalError::Notation),
    };
    let right = match input.as_bytes().last() {
        Some(b']') => true,
        Some(b')') => false,
        _ => return Err(IntervalError::Notation),
    };
    let mut terms = split_top_level_commas(&input[1..input.len() - 1]);
    let (Some(start), Some(end), None) = (terms.next(), terms.next(), terms.next()) else {
        return Err(IntervalError::Notation);
    };
    let interval = Interval {
        start: Endpoint {
            value: calculate_fraction(start).map_err(IntervalError::Evaluation)?,
            included: left,
        },
        end: Endpoint {
            value: calculate_fraction(end).map_err(IntervalError::Evaluation)?,
            included: right,
        },
    };
    if interval.start.value > interval.end.value {
        return Err(IntervalError::Reversed);
    }
    Ok(interval.is_nonempty().then_some(interval))
}

fn union_length(intervals: Vec<Interval>) -> Result<String, IntervalError> {
    let mut length = BigRational::default();
    for interval in intervals {
        length += interval.end.value - interval.start.value;
        ensure_exact_size(&length).map_err(IntervalError::Evaluation)?;
    }
    Ok(length.to_string())
}

fn intersect_intervals(intervals: Vec<Option<Interval>>) -> Option<Interval> {
    let mut remaining = intervals.into_iter();
    let mut result = remaining.next()??;
    for interval in remaining {
        result = intersect_pair(result, &interval?)?;
    }
    Some(result)
}

fn intersect_pair(mut result: Interval, interval: &Interval) -> Option<Interval> {
    match result.start.value.cmp(&interval.start.value) {
        Ordering::Less => result.start = interval.start.clone(),
        Ordering::Equal => result.start.included &= interval.start.included,
        Ordering::Greater => {}
    }
    match result.end.value.cmp(&interval.end.value) {
        Ordering::Greater => result.end = interval.end.clone(),
        Ordering::Equal => result.end.included &= interval.end.included,
        Ordering::Less => {}
    }
    result.is_nonempty().then_some(result)
}

fn subtract_intervals(intervals: &[Option<Interval>]) -> Vec<Interval> {
    let Some((Some(first), cuts)) = intervals.split_first() else {
        return Vec::new();
    };
    subtract_ranges(vec![first.clone()], cuts.iter().flatten())
}

fn symmetric_difference(
    left: Vec<Option<Interval>>,
    right: Vec<Option<Interval>>,
) -> Vec<Interval> {
    let left = merge_intervals(left.into_iter().flatten().collect());
    let right = merge_intervals(right.into_iter().flatten().collect());
    let mut result = subtract_ranges(left.clone(), &right);
    result.extend(subtract_ranges(right, &left));
    merge_intervals(result)
}

fn subtract_ranges<'a>(
    mut remaining: Vec<Interval>,
    cuts: impl IntoIterator<Item = &'a Interval>,
) -> Vec<Interval> {
    for cut in cuts {
        remaining = remaining
            .into_iter()
            .flat_map(|part| subtract_one_interval(part, cut))
            .flatten()
            .collect();
    }
    remaining
}

fn subtract_one_interval(source: Interval, cut: &Interval) -> [Option<Interval>; 2] {
    let Some(overlap) = intersect_pair(source.clone(), cut) else {
        return [Some(source), None];
    };
    let left = Interval {
        start: source.start,
        end: Endpoint {
            value: overlap.start.value,
            included: !overlap.start.included,
        },
    };
    let right = Interval {
        start: Endpoint {
            value: overlap.end.value,
            included: !overlap.end.included,
        },
        end: source.end,
    };
    [
        left.is_nonempty().then_some(left),
        right.is_nonempty().then_some(right),
    ]
}

fn merge_intervals(mut intervals: Vec<Interval>) -> Vec<Interval> {
    intervals.sort_unstable_by(|left, right| {
        left.start
            .value
            .cmp(&right.start.value)
            .then_with(|| right.start.included.cmp(&left.start.included))
    });
    let mut merged: Vec<Interval> = Vec::new();
    for interval in intervals {
        if let Some(last) = merged.last_mut() {
            let touching = interval.start.value == last.end.value
                && (interval.start.included || last.end.included);
            if interval.start.value < last.end.value || touching {
                match last.end.value.cmp(&interval.end.value) {
                    Ordering::Less => last.end = interval.end,
                    Ordering::Equal => last.end.included |= interval.end.included,
                    Ordering::Greater => {}
                }
                continue;
            }
        }
        merged.push(interval);
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_exact_center_radius_and_width_for_nonempty_intervals() {
        let query = "中心半径CSV [1.235,1.245]; (1/2,3/2]; ∅; [5,5]; (6,6)";
        assert!(is_interval_report(query));
        assert_eq!(
            calculate_intervals(query).as_deref(),
            Ok(concat!(
                "区间,中心,半径,宽度\r\n",
                "\"[247/200,249/200]\",31/25,1/200,1/100\r\n",
                "\"(1/2,3/2]\",1,1/2,1\r\n",
                "\"[5,5]\",5,0,0",
            ))
        );
        assert_eq!(
            calculate_intervals("center-radius-csv ∅").as_deref(),
            Ok("区间,中心,半径,宽度")
        );
        assert_eq!(
            calculate_intervals("中心半径CSV [3,1]"),
            Err(IntervalError::Reversed)
        );
    }

    #[test]
    fn intersects_exact_numbers_and_accounts_for_both_endpoint_kinds() {
        for (query, expected) in [
            ("交集 [1/2,3); (2,5]", "(2,3)"),
            ("INTERSECT [0,1]; [1,3]", "[1,1]"),
            ("交集 [0,1); [1,3]", EMPTY_SET),
            ("交集 [0,9]; (2,4]; [2,4)", "(2,4)"),
            ("交集 [0,9]; (3,3]", EMPTY_SET),
            ("交集 ［－１，comb(3,2)］；［0,1］", "[0,1]"),
        ] {
            assert_eq!(
                calculate_intervals(query).as_deref(),
                Ok(expected),
                "{query}"
            );
        }
    }

    #[test]
    fn checks_exact_membership_and_endpoints_across_multiple_ranges() {
        for (query, expected) in [
            ("包含 1/2 @ [0,1/2]; (2,4]", "属于给定区间"),
            ("包含 1/2 @ [0,1/2); (2,4]", "不属于给定区间"),
            ("contains 0.1+0.2 @ [3/10,3/10]", "属于给定区间"),
            ("包含 0 @ [0,0); (0,0]", "不属于给定区间"),
            ("包含 2 @ [0,2); [2,3]", "属于给定区间"),
        ] {
            assert_eq!(
                calculate_intervals(query).as_deref(),
                Ok(expected),
                "{query}"
            );
        }
        assert_eq!(
            calculate_intervals("包含 1/2 @"),
            Err(IntervalError::PointAndIntervals)
        );
        assert_eq!(
            calculate_intervals("包含 0 @ [0,1]; [3,2]"),
            Err(IntervalError::Reversed)
        );
    }

    #[test]
    fn symmetric_difference_preserves_singletons_and_merges_each_input_group() {
        for (query, expected) in [
            ("对称差 [0,3]; [8,9] @ [2,5]", "[0,2)\n(3,5]\n[8,9]"),
            ("对称差集 [1/2,2]; [1,3] @ (1/2,3)", "[1/2,1/2]\n[3,3]"),
            ("symmetric-difference [0,1]; [1,2] @ [0,2]", EMPTY_SET),
            ("对称差 [0,0) @ [1,2)", "[1,2)"),
            ("对称差 [0,1) ＠ [1,2]", "[0,2]"),
            ("对称差 [0,1] @ [1,2]", "[0,1)\n(1,2]"),
        ] {
            assert_eq!(
                calculate_intervals(query).as_deref(),
                Ok(expected),
                "{query}"
            );
        }
        assert_eq!(
            calculate_intervals("对称差 [0,1] @"),
            Err(IntervalError::TwoGroups)
        );
        let too_many = ["[0,1]"; MAX_INTERVALS].join(";");
        assert_eq!(
            calculate_intervals(&format!("对称差 {too_many} @ [2,3]")),
            Err(IntervalError::Count)
        );
    }

    #[test]
    fn subtracts_multiple_ranges_and_preserves_unremoved_boundary_points() {
        for (query, expected) in [
            ("差集 [0,10]; [2,4]; (6,8)", "[0,2)\n(4,6]\n[8,10]"),
            ("DIFFERENCE [0,1]; (0,1)", "[0,0]\n[1,1]"),
            ("差集 (0,1); [0,0]; [1,1]", "(0,1)"),
            ("差集 (0,1]; [0,2)", EMPTY_SET),
            ("差集 [0,4]; [2,2]; (2,3]", "[0,2)\n(3,4]"),
        ] {
            assert_eq!(
                calculate_intervals(query).as_deref(),
                Ok(expected),
                "{query}"
            );
        }
        assert_eq!(
            calculate_intervals("差集 [0,4]; (1,1); [3,2]"),
            Err(IntervalError::Reversed)
        );
    }

    #[test]
    fn sums_exact_coverage_lengths_after_merging_overlaps() {
        for (query, expected) in [
            ("长度 [0,3]; [2,5]; [8,9]", "6"),
            ("总长度 [0,1/3]; (1/4,1/2]; [2,2]", "1/2"),
            ("TOTAL-LENGTH (-3/2,-1/2); [0,2]", "3"),
            ("长度 (0,1); (1,2)", "2"),
            ("长度 (1,1); [2,2]", "0"),
        ] {
            assert_eq!(
                calculate_intervals(query).as_deref(),
                Ok(expected),
                "{query}"
            );
        }
    }

    #[test]
    fn merges_only_when_the_union_has_no_gap_and_validates_all_ranges() {
        for (query, expected) in [
            ("合并 [0,1); [1,2]; (3,4)", "[0,2]\n(3,4)"),
            ("union (2,3]; [1,2)", "[1,2)\n(2,3]"),
            ("合并 (1,4); [1,4]; (3,3]", "[1,4]"),
            ("合并 [0,1); [1,1]\n(1,2]", "[0,2]"),
            ("合并 (3,3); [3,3)", EMPTY_SET),
        ] {
            assert_eq!(
                calculate_intervals(query).as_deref(),
                Ok(expected),
                "{query}"
            );
        }
        assert_eq!(
            calculate_intervals("交集 (1,1); [2,1]"),
            Err(IntervalError::Reversed)
        );
        assert_eq!(
            calculate_intervals("合并 (1)"),
            Err(IntervalError::Notation)
        );
        assert_eq!(
            calculate_intervals("合并 (3,4] ; a"),
            Err(IntervalError::Notation)
        );
        let too_many = format!("合并 {}", ["[0,1]"; MAX_INTERVALS + 1].join(";"));
        assert_eq!(calculate_intervals(&too_many), Err(IntervalError::Count));
    }
}
