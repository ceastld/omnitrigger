use std::{
    borrow::Cow,
    cmp::{Ordering, Reverse},
    collections::{HashMap, HashSet},
    fmt::Write as _,
    iter::Peekable,
    num::NonZeroUsize,
    ops::Range,
    sync::OnceLock,
};

use base64::{
    engine::general_purpose::{
        GeneralPurpose, STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD,
    },
    Engine,
};
use regex::{Matches, Regex, RegexBuilder};
use sha2::{Digest, Sha256, Sha512};
use unicode_normalization::{char::canonical_combining_class, UnicodeNormalization};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::{
    calculator::{narrow_ascii_graphic, FULLWIDTH_ASCII_OFFSET},
    csv_tools::{append_bounded_csv_row, csv_cell},
    examples::search_key,
    fraction::parse_fraction_literal,
    operators::{json_argument_and_tail, select_index_ranges, IndexRangeError},
};

const MAX_EXPANDED_TEXT_BYTES: usize = 1024 * 1024;
const MAX_WINDOWS_COMMAND_UNITS: usize = 32_766;
pub(super) const MAX_PADDING_WIDTH: usize = 4096;
const MAX_REGEX_FREQUENCY_INPUT_BYTES: usize = 16 * 1024;
const MAX_DIFF_LINES: usize = 512;
const MAX_COMPARISON_GRAPHEMES: usize = 512;
pub(super) const MAX_TEXT_COMPARISON_WORK: usize = 1024 * 1024;
const MAX_PIPELINE_STEPS: usize = 8;
const CRC32_TABLE: [u32; 256] = crc_table(0xedb8_8320);
const CRC32C_TABLE: [u32; 256] = crc_table(0x82f6_3b78);

#[derive(Clone, Copy)]
pub(super) enum TextLengthUnit {
    Graphemes,
    CodePoints,
    Utf16Units,
    Utf8Bytes,
}

impl TextLengthUnit {
    pub(super) fn parse(label: &str) -> Option<Self> {
        match label.trim().to_ascii_lowercase().as_str() {
            "字素" | "字素簇" | "graphemes" => Some(Self::Graphemes),
            "码位" | "codepoints" => Some(Self::CodePoints),
            "utf-16 单元" | "utf16" => Some(Self::Utf16Units),
            "utf-8 字节" | "utf8" | "bytes" => Some(Self::Utf8Bytes),
            _ => None,
        }
    }

    pub(super) fn count(self, text: &str) -> usize {
        match self {
            Self::Graphemes => text.graphemes(true).count(),
            Self::CodePoints => text.chars().count(),
            Self::Utf16Units => text.encode_utf16().count(),
            Self::Utf8Bytes => text.len(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TextError {
    MissingText,
    UnclosedQuote,
    IncompleteTransform,
    UnknownOperation,
    PipelineArguments,
    PipelineStep { index: usize, cause: &'static str },
    IncompleteReplacement,
    InvalidReplacementArguments,
    IncompleteTextArgument,
    InvalidTextArgument,
    InvalidLineTemplate,
    ArgumentArray,
    ArgumentNull,
    WindowsCommandLimit,
    IncompleteLineComparison,
    InvalidLineComparison,
    TooManyDiffLines,
    DiffContextArguments,
    TooManyEditGraphemes,
    TooManyCommonSubstringGraphemes,
    EditDistanceWorkLimit,
    CommonSubstringWorkLimit,
    EmptyDelimiter,
    InvalidColumn,
    CsvColumnCount,
    CsvTextColumns,
    FixedWidthColumns,
    MissingColumn,
    InvalidLineRange,
    EdgeLineCount,
    InvalidLineStep,
    EmptyLineLimit,
    InvalidGraphemeRange,
    LinePaddingArguments,
    MissingLine,
    InvalidNumberLine,
    InvalidLineNumbering,
    LineNumberOverflow,
    InvalidLineEnding,
    EmptySearchText,
    LineContextArguments,
    InvalidRegex,
    IncompleteRegexGroup,
    UnknownRegexGroup,
    MissingRegexCaptures,
    ResultTooLarge,
    RegexFrequencyInputTooLarge,
    RegexLineCountInputTooLarge,
    NullCharacter,
    InvalidBase64,
    InvalidBase32,
    InvalidTabWidth,
    InvalidHexBytes,
    InvalidUtf8,
    InvalidHexUtf16Units,
    InvalidUtf16,
    InvalidCodePoint,
    UnicodeNormalizationArguments,
    InvalidJsonString,
}

impl TextError {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::MissingText => "输入要统计的文字",
            Self::UnclosedQuote => "补全引号后继续",
            Self::IncompleteTransform => "输入操作和文本，例如 文本: 大写 hello",
            Self::UnknownOperation => "输入 ? 文本 查看可用操作",
            Self::PipelineArguments => {
                "填写 1 至 8 个文本操作名及原文，例如 [\"去空行\",\"按行去重\"]"
            }
            Self::PipelineStep { cause, .. } => cause,
            Self::IncompleteReplacement => "输入查找内容、替换内容和原文",
            Self::InvalidReplacementArguments => "查找内容和替换内容要加引号，并用空格分隔",
            Self::IncompleteTextArgument => "输入带引号的内容和原文",
            Self::InvalidTextArgument => "第一个参数要加引号，并和原文用空格分开",
            Self::InvalidLineTemplate => "模板用 {行} 和 {序号} 填入内容，用 {{ 和 }} 输出花括号",
            Self::ArgumentArray => "请填写 JSON 字符串数组，例如 [\"茶\",\"咖啡\"]",
            Self::ArgumentNull => "参数文本不能包含空字符 U+0000",
            Self::WindowsCommandLimit => "参数段超过 Windows 命令行的长度上限",
            Self::IncompleteLineComparison => "输入两组加引号的文本，组间用空格分开",
            Self::InvalidLineComparison => "用空格分隔两组加引号的文本",
            Self::TooManyDiffLines => "逐行比较最多支持每组 512 行",
            Self::DiffContextArguments => {
                "填写变更前后的行数和两段加引号的文本，例如 [1,2] \"旧值\" \"新值\""
            }
            Self::TooManyEditGraphemes => "编辑距离最多支持每段 512 个字素簇",
            Self::TooManyCommonSubstringGraphemes => "公共片段最多支持每段 512 个字素簇",
            Self::EditDistanceWorkLimit => "编辑距离计算量过大，请缩小数据范围",
            Self::CommonSubstringWorkLimit => "公共片段计算量过大，请缩小数据范围",
            Self::EmptyDelimiter => "分隔符不能为空",
            Self::InvalidColumn => "输入从 1 开始的列号，例如 文本: 取列 \"\\t\" 2",
            Self::MissingColumn => "至少一行的列数不足",
            Self::CsvColumnCount => "填写 1 至 128 的列数，例如 文本: 按行分组CSV 3",
            Self::CsvTextColumns => "用 JSON 数组填写 2 至 128 段文本，每段对应一列",
            Self::FixedWidthColumns => {
                "用 JSON 数组填写 1 至 32 个列宽，每项为 1 至 4096，例如 [3,4]"
            }
            Self::InvalidLineRange => "输入从 1 开始的行号或区间，例如 文本: 取行 2,4-6",
            Self::EdgeLineCount => "填写正整数行数，例如 文本: 取末尾行 2",
            Self::InvalidLineStep => "填写起始行号和正整数步长，例如 文本: 间隔取行 2,3",
            Self::InvalidLineNumbering => "用 JSON 填写起始编号和步长，例如 [100,10]",
            Self::LineNumberOverflow => "至少一个编号超出 64 位有符号整数范围",
            Self::EmptyLineLimit => "填写每段空行最多保留的行数，例如 文本: 空行上限 2",
            Self::LineContextArguments => "填写关键词、前置行数和后置行数，例如 [\"错误\",1,2]",
            Self::InvalidGraphemeRange => "填写字素位置或区间，例如 2-4 或 -3..-1。负数从末尾计",
            Self::LinePaddingArguments => {
                "用 JSON 填写宽度和一个非换行字符，例如 [4,\"0\"]。宽度为 0 至 4096"
            }
            Self::MissingLine => "指定行号超出了文本行数",
            Self::InvalidNumberLine => "每行请输入一个数字或分数，例如 -2.5、3/2 或 1e2",
            Self::InvalidLineEnding => "填写 LF 或 CRLF，然后粘贴原文",
            Self::EmptySearchText => "请输入要查找的文字",
            Self::InvalidRegex => "请检查或缩短正则表达式",
            Self::IncompleteRegexGroup => "输入组名或组号、带引号的正则表达式和原文",
            Self::UnknownRegexGroup => "正则表达式中没有指定的捕获组",
            Self::MissingRegexCaptures => "请用括号定义至少一个要输出为列的捕获组",
            Self::ResultTooLarge => "文本结果超过 1 MiB",
            Self::RegexFrequencyInputTooLarge => "正则频数的原文超过 16 KiB",
            Self::RegexLineCountInputTooLarge => "正则逐行计数的原文超过 16 KiB",
            Self::NullCharacter => "结果含空字符，无法完整复制",
            Self::InvalidBase64 => "Base64 编码无效",
            Self::InvalidBase32 => "Base32 编码无效",
            Self::InvalidTabWidth => "输入正整数制表位宽度，再粘贴原文，例如 文本: 展开制表符 4",
            Self::InvalidHexBytes => "输入成对的十六进制数字，例如 E5 8C 97",
            Self::InvalidUtf8 => "解码结果不是 UTF-8 文本",
            Self::InvalidHexUtf16Units => {
                "每个 UTF-16 码元使用四位十六进制数字，例如 5317 D83D DE00"
            }
            Self::InvalidUtf16 => "UTF-16 代理码元必须成对且顺序正确",
            Self::InvalidCodePoint => "输入以空格分隔的 Unicode 码位，例如 U+5317 U+4EAC",
            Self::UnicodeNormalizationArguments => "填写 NFC、NFD、NFKC 或 NFKD，再输入文本",
            Self::InvalidJsonString => "请输入带双引号的 JSON 字符串",
        }
    }
}

fn text_payload(input: &str) -> Result<&str, TextError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(TextError::MissingText);
    }
    match input.chars().next() {
        Some('"') => input[1..].strip_suffix('"').ok_or(TextError::UnclosedQuote),
        Some('“') => input['“'.len_utf8()..]
            .strip_suffix('”')
            .ok_or(TextError::UnclosedQuote),
        _ => Ok(input),
    }
}

pub(super) fn count_text(input: &str) -> Result<String, TextError> {
    let text = text_payload(input)?;
    let characters = text.graphemes(true).count();
    Ok(format!("{characters} 字符 · {} UTF-8 字节", text.len()))
}

pub(super) fn is_raw_text_operation(operation: &str) -> bool {
    operation == "原文" || operation.eq_ignore_ascii_case("raw")
}

pub(super) fn is_fixed_width_csv_operation(operation: &str) -> bool {
    operation.eq_ignore_ascii_case("定宽转CSV") || operation.eq_ignore_ascii_case("fixed-width-csv")
}

fn is_line_lengths_csv_operation(operation: &str) -> bool {
    operation.eq_ignore_ascii_case("行长度CSV")
        || operation.eq_ignore_ascii_case("line-lengths-csv")
}

fn is_display_width_csv_operation(operation: &str) -> bool {
    operation.eq_ignore_ascii_case("显示列宽CSV")
        || operation.eq_ignore_ascii_case("display-width-csv")
}

pub(super) fn preserves_operand_trailing_whitespace(operation: &str) -> bool {
    is_raw_text_operation(operation)
        || line_whitespace_trimmer(operation).is_some()
        || is_line_end_whitespace_csv_operation(operation)
        || is_unusual_whitespace_csv_operation(operation)
        || is_default_ignorable_csv_operation(operation)
        || is_line_break_positions_csv_operation(operation)
        || is_paragraphs_csv_operation(operation)
        || is_fixed_width_csv_operation(operation)
        || is_line_lengths_csv_operation(operation)
        || is_display_width_csv_operation(operation)
        || is_indent_width_csv_operation(operation)
        || operation.eq_ignore_ascii_case("展开制表符")
        || operation.eq_ignore_ascii_case("expand-tabs")
        || operation.eq_ignore_ascii_case("缩进转制表符")
        || operation.eq_ignore_ascii_case("unexpand-indent")
        || operation.eq_ignore_ascii_case("缩进转空格")
        || operation.eq_ignore_ascii_case("expand-indent")
        || operation.eq_ignore_ascii_case("按显示宽度展开制表符")
        || operation.eq_ignore_ascii_case("expand-display-tabs")
}

pub(super) fn text_csv_report(input: &str) -> Option<Result<String, TextError>> {
    let (operation, text) = input.split_once(char::is_whitespace)?;
    let text = input[operation.len()..]
        .strip_prefix("\r\n")
        .unwrap_or(text);
    if is_fixed_width_csv_operation(operation) {
        return Some(fixed_width_csv(text));
    }
    if is_line_lengths_csv_operation(operation) {
        return Some(line_lengths_csv(text));
    }
    if is_line_end_whitespace_csv_operation(operation) {
        return Some(line_end_whitespace_csv(text));
    }
    if is_unusual_whitespace_csv_operation(operation) {
        return Some(character_positions_csv(
            text,
            "行号,列号,空白码位",
            |ch| ch.is_whitespace() && !matches!(ch, ' ' | '\t'),
        ));
    }
    if is_default_ignorable_csv_operation(operation) {
        static DEFAULT_IGNORABLE: OnceLock<Regex> = OnceLock::new();
        let pattern = DEFAULT_IGNORABLE.get_or_init(|| {
            Regex::new(r"\p{Default_Ignorable_Code_Point}").expect("Unicode 默认忽略属性")
        });
        return Some(character_positions_csv(
            text,
            "行号,列号,默认忽略码位",
            |ch| pattern.is_match(ch.encode_utf8(&mut [0; 4])),
        ));
    }
    if is_line_break_positions_csv_operation(operation) {
        return Some(line_break_positions_csv(text));
    }
    if is_paragraphs_csv_operation(operation) {
        return Some(paragraphs_csv(text));
    }
    if is_display_width_csv_operation(operation) {
        return Some(display_width_csv(text));
    }
    if is_indent_width_csv_operation(operation) {
        return Some(indent_width_csv(text));
    }
    match operation.to_ascii_lowercase().as_str() {
        "编号csv" | "number-lines-csv" => Some(number_lines_csv(text)),
        "取行csv" | "pick-lines-csv" => Some(select_text_line_ranges_csv(text)),
        "重复位置csv" | "duplicate-line-positions-csv" => {
            Some(duplicate_line_positions_csv(text))
        }
        "行频数csv" | "line-frequency-csv" => Some(line_frequencies_csv(text)),
        "搜索行csv" | "search-lines-csv" => {
            Some(search_text_lines_csv(text, TextWordMatch::All))
        }
        "搜索任一csv" | "search-any-lines-csv" => {
            Some(search_text_lines_csv(text, TextWordMatch::Any))
        }
        "排除关键词csv" | "exclude-keyword-lines-csv" => {
            Some(search_text_lines_csv(text, TextWordMatch::Exclude))
        }
        "关键词统计csv" | "line-keyword-summary-csv" => Some(line_keyword_summary_csv(text)),
        "正则保留行csv" | "keep-regex-lines-csv" => {
            Some(filter_regex_lines(text, true, LineOutput::Csv))
        }
        "正则排除行csv" | "exclude-regex-lines-csv" => {
            Some(filter_regex_lines(text, false, LineOutput::Csv))
        }
        "正则逐行计数csv" | "regex-line-count-csv" => Some(regex_line_counts_csv(text)),
        "连续计数csv" | "count-consecutive-lines-csv" => {
            Some(count_consecutive_lines_csv(text))
        }
        "markdown标题csv" | "markdown-headings-csv" => Some(markdown_headings_csv(text)),
        "逐行比较csv" | "diff-lines-csv" => Some(diff_lines(text, LineOutput::Csv, None)),
        "差异上下文csv" | "diff-context-csv" => Some(diff_context_csv(text)),
        "差异块csv" | "diff-blocks-csv" => Some(diff_blocks_csv(text)),
        "首处差异csv" | "first-difference-csv" => Some(first_difference_csv(text)),
        "正则取表" | "regex-to-csv" => Some(regex_captures_to_csv(text, false)),
        "正则定位取表" | "regex-positions-to-csv" => Some(regex_captures_to_csv(text, true)),
        "正则替换明细csv" | "regex-replacement-csv" => Some(regex_replacement_csv(text)),
        "正则频数csv" | "regex-frequency-csv" => Some(regex_group_frequency_csv(text)),
        _ => None,
    }
}

pub(super) fn transform_text(input: &str) -> Result<String, TextError> {
    if let Some(report) = text_csv_report(input) {
        return report;
    }
    let (operation, text) = input
        .split_once(char::is_whitespace)
        .ok_or(TextError::IncompleteTransform)?;
    if is_raw_text_operation(operation) {
        return Ok(text.to_owned());
    }
    if let Some(trim) = line_whitespace_trimmer(operation) {
        let text = input[operation.len()..]
            .strip_prefix("\r\n")
            .unwrap_or(text);
        return Ok(transform_line_slices(text, logical_newline_pattern(), trim));
    }
    let operation = operation.to_ascii_lowercase();
    match operation.as_str() {
        "依次处理" | "pipeline" => return transform_text_pipeline(text),
        "替换" | "replace" => return replace_text(text),
        "正则替换" | "regex-replace" => return replace_regex(text),
        "按行拼接" | "join-lines" => return join_lines(text),
        "逐行配对" | "zip-lines" => return pair_lines_as_csv(text),
        "按行分组csv" | "chunk-lines-csv" => return chunk_lines_as_csv(text),
        "拆分成行" | "split-lines" => return split_lines(text),
        "转换换行" | "convert-line-endings" => return convert_line_endings(text),
        "展开制表符" | "expand-tabs" => {
            return expand_text_tabs(text, |run| run.chars().count())
        }
        "缩进转制表符" | "unexpand-indent" => return convert_line_indent(text, true),
        "缩进转空格" | "expand-indent" => return convert_line_indent(text, false),
        "按显示宽度展开制表符" | "expand-display-tabs" => {
            return expand_text_tabs(text, UnicodeWidthStr::width)
        }
        "正则拆分成行" | "regex-split-lines" => {
            let (pattern, text) = regex_text_argument(text)?;
            return Ok(pattern.split(text).collect::<Vec<_>>().join("\n"));
        }
        "逐行加前缀" | "prefix-lines" => return decorate_lines(text, true),
        "逐行加后缀" | "suffix-lines" => return decorate_lines(text, false),
        "逐行模板" | "template-lines" => return apply_line_template(text),
        "逐行去前缀" | "strip-line-prefix" => return strip_line_decoration(text, true),
        "逐行去后缀" | "strip-line-suffix" => return strip_line_decoration(text, false),
        "逐行截取" | "slice-lines" => return slice_line_graphemes(text),
        "左填充" | "left-pad-lines" => return pad_text_lines(text, true),
        "右填充" | "right-pad-lines" => return pad_text_lines(text, false),
        "unicode规范化" | "unicode-normalize" => return normalize_unicode(text),
        "取列" | "column" => return select_text_column(text),
        "取行" | "pick-lines" => return select_text_line_ranges(text, true),
        "取开头行" | "head-lines" => return take_edge_lines(text, false),
        "取末尾行" | "tail-lines" => return take_edge_lines(text, true),
        "间隔取行" | "stride-lines" => return take_spaced_lines(text),
        "空行上限" | "limit-empty-lines" => {
            let (limit, text) = text
                .trim_start()
                .split_once(char::is_whitespace)
                .ok_or(TextError::EmptyLineLimit)?;
            let limit = limit
                .parse::<usize>()
                .map_err(|_| TextError::EmptyLineLimit)?;
            return Ok(limit_empty_lines(text_payload(text)?, limit));
        }
        "删行" | "drop-lines" => return select_text_line_ranges(text, false),
        "搜索行" | "search-lines" => return search_text_lines(text, TextWordMatch::All),
        "搜索任一" | "search-any-lines" => return search_text_lines(text, TextWordMatch::Any),
        "排除关键词" | "exclude-keyword-lines" => {
            return search_text_lines(text, TextWordMatch::Exclude)
        }
        "保留行" | "keep-lines" => return filter_lines(text, true),
        "排除行" | "exclude-lines" => return filter_lines(text, false),
        "匹配上下文" | "context-lines" => {
            return match_line_context(text, false, LineOutput::Text)
        }
        "正则上下文" | "regex-context-lines" => {
            return match_line_context(text, true, LineOutput::Text)
        }
        "匹配上下文csv" | "context-lines-csv" => {
            return match_line_context(text, false, LineOutput::Csv)
        }
        "正则上下文csv" | "regex-context-lines-csv" => {
            return match_line_context(text, true, LineOutput::Csv)
        }
        "共有行" | "行交集" | "intersect-lines" => {
            return compare_line_sets(text, LineSetOperation::Intersection);
        }
        "行差集" | "subtract-lines" => {
            return compare_line_sets(text, LineSetOperation::FirstOnly);
        }
        "行并集" | "union-lines" => return compare_line_sets(text, LineSetOperation::Union),
        "行对称差" | "symmetric-difference-lines" => {
            return compare_line_sets(text, LineSetOperation::SymmetricDifference);
        }
        "逐行比较" | "diff-lines" => return diff_lines(text, LineOutput::Text, None),
        "编辑距离" | "edit-distance" | "levenshtein" => return edit_distance(text),
        "公共片段" | "common-substring" => return common_substring(text),
        "正则保留行" | "keep-regex-lines" => {
            return filter_regex_lines(text, true, LineOutput::Text);
        }
        "正则排除行" | "exclude-regex-lines" => {
            return filter_regex_lines(text, false, LineOutput::Text);
        }
        "正则计数" | "regex-count" => {
            let (pattern, text) = regex_text_argument(text)?;
            return Ok(format!("{} 处匹配", pattern.find_iter(text).count()));
        }
        "正则提取" | "regex-extract" => {
            let (pattern, text) = regex_text_argument(text)?;
            return Ok(text
                .lines()
                .filter_map(|line| pattern.find(line).map(|matched| matched.as_str()))
                .collect::<Vec<_>>()
                .join("\n"));
        }
        "正则提取全部" | "regex-extract-all" => {
            let (pattern, text) = regex_text_argument(text)?;
            return Ok(pattern
                .find_iter(text)
                .filter(|matched| !matched.is_empty())
                .map(|matched| matched.as_str())
                .collect::<Vec<_>>()
                .join("\n"));
        }
        "正则取组" | "regex-capture" => return extract_regex_group(text),
        "json还原" | "json-unquote" => return decode_json_string(text),
        _ => {}
    }
    transform_text_payload(&operation, text_payload(text)?)
}

fn transform_text_payload(operation: &str, text: &str) -> Result<String, TextError> {
    if let Some(trim) = line_whitespace_trimmer(operation) {
        return Ok(transform_line_slices(text, logical_newline_pattern(), trim));
    }
    match operation {
        "大写" | "upper" | "uppercase" => Ok(text.to_uppercase()),
        "小写" | "lower" | "lowercase" => Ok(text.to_lowercase()),
        "长度详情" | "length-details" => Ok(format!(
            "{} 字素簇 · {} Unicode 码位\n{} UTF-16 单元 · {} UTF-8 字节",
            TextLengthUnit::Graphemes.count(text),
            TextLengthUnit::CodePoints.count(text),
            TextLengthUnit::Utf16Units.count(text),
            TextLengthUnit::Utf8Bytes.count(text)
        )),
        "显示空白" | "show-whitespace" => Ok(show_whitespace(text)),
        "字频" | "字符频数" | "grapheme-frequency" => Ok(count_graphemes(text)),
        "词频" | "word-frequency" => Ok(frequency_csv("词语", text.unicode_words())),
        "去ansi样式" | "strip-ansi-style" => Ok(strip_ansi_styles(text)),
        "下划线命名" | "snake-case" => Ok(join_identifier_words(text, "_")),
        "短横线命名" | "kebab-case" => Ok(join_identifier_words(text, "-")),
        "小驼峰命名" | "camel-case" => Ok(camel_case(text, false)),
        "大驼峰命名" | "pascal-case" => Ok(camel_case(text, true)),
        "转半角" | "halfwidth" => Ok(text
            .chars()
            .map(|ch| match ch {
                '\u{3000}' => ' ',
                _ => narrow_ascii_graphic(ch),
            })
            .collect()),
        "转全角" | "fullwidth" => Ok(text
            .chars()
            .map(|ch| match ch {
                ' ' => '\u{3000}',
                '!'..='~' => char::from_u32(u32::from(ch) + FULLWIDTH_ASCII_OFFSET).unwrap_or(ch),
                _ => ch,
            })
            .collect()),
        "拉丁去重音" | "strip-latin-accents" => Ok(strip_latin_accents(text)),
        "合并空白" | "collapse" => Ok(text.split_whitespace().collect::<Vec<_>>().join(" ")),
        "正则转义" | "regex-escape" => Ok(regex::escape(text)),
        "逐行去空白" | "trim-lines" => {
            Ok(text.lines().map(str::trim).collect::<Vec<_>>().join("\n"))
        }
        "去公共缩进" | "dedent" => Ok(remove_common_indent(text)),
        "公共前缀" | "common-prefix" => Ok(common_line_affix(text, false)),
        "公共后缀" | "common-suffix" => Ok(common_line_affix(text, true)),
        "换行统计" | "line-ending-counts" => Ok(count_line_endings(text)),
        "倒序" | "reverse" => Ok(text.graphemes(true).rev().collect()),
        "按行倒序" | "reverse-lines" => Ok(text.lines().rev().collect::<Vec<_>>().join("\n")),
        "按行去重" | "unique-lines" => Ok(join_distinct_lines(text.lines())),
        "按行去重留末" | "unique-lines-last" => {
            let mut lines = distinct_lines(text.lines().rev()).collect::<Vec<_>>();
            lines.reverse();
            Ok(lines.join("\n"))
        }
        "按行排序" | "sort-lines" => {
            let mut lines: Vec<_> = text.lines().collect();
            lines.sort_unstable();
            Ok(lines.join("\n"))
        }
        "自然排序" | "natural-sort" => {
            let mut lines: Vec<_> = text.lines().collect();
            lines.sort_by(|left, right| compare_natural(left, right));
            Ok(lines.join("\n"))
        }
        "数值排序" | "sort-numeric" => sort_numeric_lines(text, false),
        order @ ("按长度排序" | "sort-line-length" | "按长度降序" | "sort-line-length-desc") =>
        {
            let mut lines: Vec<_> = text.lines().collect();
            if matches!(order, "按长度降序" | "sort-line-length-desc") {
                lines.sort_by_cached_key(|line| Reverse(line.graphemes(true).count()));
            } else {
                lines.sort_by_cached_key(|line| line.graphemes(true).count());
            }
            Ok(lines.join("\n"))
        }
        "数值降序" | "sort-numeric-desc" => sort_numeric_lines(text, true),
        "去空行" | "remove-empty-lines" => Ok(text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")),
        "合并空行" | "collapse-empty-lines" => Ok(limit_empty_lines(text, 1)),
        "按行编号" | "number-lines" => Ok(text
            .lines()
            .enumerate()
            .map(|(index, line)| format!("{}\t{line}", index + 1))
            .collect::<Vec<_>>()
            .join("\n")),
        "按行计数" | "line-counts" => Ok(count_lines(text)),
        "sha256" | "sha-256" => Ok(format!("{:x}", Sha256::digest(text.as_bytes()))),
        "sha512" | "sha-512" => Ok(format!("{:x}", Sha512::digest(text.as_bytes()))),
        "crc32" | "crc-32" => Ok(format!("{:08x}", crc32(text.as_bytes(), &CRC32_TABLE))),
        "crc32c" | "crc-32c" => Ok(format!("{:08x}", crc32(text.as_bytes(), &CRC32C_TABLE))),
        "base64编码" | "base64-encode" => Ok(STANDARD.encode(text)),
        "base64解码" | "base64-decode" => decode_base64(text, &STANDARD, &STANDARD_NO_PAD),
        "base64url编码" | "base64url-encode" => Ok(URL_SAFE_NO_PAD.encode(text)),
        "base64url解码" | "base64url-decode" => decode_base64(text, &URL_SAFE, &URL_SAFE_NO_PAD),
        "base32编码" | "base32-encode" => {
            Ok(encode_base32(text.as_bytes(), Base32Alphabet::Standard))
        }
        "base32解码" | "base32-decode" => decode_base32(text, Base32Alphabet::Standard),
        "base32hex编码" | "base32hex-encode" => {
            Ok(encode_base32(text.as_bytes(), Base32Alphabet::ExtendedHex))
        }
        "base32hex解码" | "base32hex-decode" => decode_base32(text, Base32Alphabet::ExtendedHex),
        "utf8编码" | "utf8-hex" => Ok(encode_hex_units(text.bytes(), 2)),
        "utf8解码" | "utf8-hex-decode" => decode_utf8_bytes(text),
        "utf16编码" | "utf16-hex" => Ok(encode_hex_units(text.encode_utf16(), 4)),
        "utf16解码" | "utf16-hex-decode" => decode_utf16_units(text),
        "码位" | "codepoints" => Ok(encode_code_points(text)),
        "码位表" | "codepoint-table" => codepoint_table(text),
        "码位解码" | "codepoints-decode" => decode_code_points(text),
        "json转义" | "json-quote" => {
            Ok(serde_json::to_string(text).expect("字符串可以序列化为 JSON"))
        }
        "json还原" | "json-unquote" => decode_json_string(text),
        "html转义" | "html-escape" => Ok(escape_html(text)),
        "html还原" | "html-unescape" => Ok(unescape_html(text)),
        "markdown转义" | "markdown-escape" => Ok(escape_markdown(text)),
        "markdown还原" | "markdown-unescape" => Ok(unescape_markdown(text)),
        "windows参数" | "windows-arguments" => windows_arguments(text),
        "powershell数组" | "powershell-array" => powershell_array(text),
        "posix参数" | "posix-arguments" => posix_arguments(text),
        _ => Err(TextError::UnknownOperation),
    }
}

fn argument_strings(input: &str) -> Result<Vec<String>, TextError> {
    let arguments: Vec<String> =
        serde_json::from_str(input).map_err(|_| TextError::ArgumentArray)?;
    if arguments.iter().any(|argument| argument.contains('\0')) {
        return Err(TextError::ArgumentNull);
    }
    Ok(arguments)
}

fn windows_arguments(input: &str) -> Result<String, TextError> {
    let arguments = argument_strings(input)?;
    let command = crate::profiles::join_arguments(&arguments);
    if command
        .encode_utf16()
        .take(MAX_WINDOWS_COMMAND_UNITS + 1)
        .count()
        > MAX_WINDOWS_COMMAND_UNITS
    {
        return Err(TextError::WindowsCommandLimit);
    }
    Ok(command)
}

fn powershell_array(input: &str) -> Result<String, TextError> {
    let arguments = argument_strings(input)?;
    let mut output = String::from("@(");
    for (index, argument) in arguments.iter().enumerate() {
        if index != 0 {
            output.push_str(", ");
        }
        output.push('\'');
        for character in argument.chars() {
            output.push(character);
            // PowerShell 把四种弯单引号也识别为引号，成对书写可保留原字符。
            if matches!(character, '\'' | '\u{2018}'..='\u{201b}') {
                output.push(character);
            }
        }
        output.push('\'');
        if output.len() >= MAX_EXPANDED_TEXT_BYTES {
            return Err(TextError::ResultTooLarge);
        }
    }
    output.push(')');
    Ok(output)
}

fn posix_arguments(input: &str) -> Result<String, TextError> {
    let arguments = argument_strings(input)?;
    let mut output = String::new();
    for argument in &arguments {
        if !output.is_empty() {
            output.push(' ');
        }
        output.push('\'');
        output.push_str(&argument.replace('\'', "'\\''"));
        output.push('\'');
        if output.len() > MAX_EXPANDED_TEXT_BYTES {
            return Err(TextError::ResultTooLarge);
        }
    }
    Ok(output)
}

fn transform_text_pipeline(input: &str) -> Result<String, TextError> {
    let (steps, data) =
        json_argument_and_tail::<Vec<String>>(input).ok_or(TextError::PipelineArguments)?;
    if !(1..=MAX_PIPELINE_STEPS).contains(&steps.len())
        || steps
            .iter()
            .any(|step| step.trim().is_empty() || step.contains(['\r', '\n', '\0']))
    {
        return Err(TextError::PipelineArguments);
    }
    let mut current = Cow::Borrowed(text_payload(data)?);
    for (index, step) in steps.iter().enumerate() {
        let step = step.trim().to_ascii_lowercase();
        let output =
            transform_text_payload(&step, &current).map_err(|error| TextError::PipelineStep {
                index: index + 1,
                cause: if error == TextError::UnknownOperation {
                    "请选择无需额外参数的文本操作，例如 逐行去空白"
                } else {
                    error.message()
                },
            })?;
        if output.len() > MAX_EXPANDED_TEXT_BYTES {
            return Err(TextError::PipelineStep {
                index: index + 1,
                cause: TextError::ResultTooLarge.message(),
            });
        }
        current = Cow::Owned(output);
    }
    Ok(current.into_owned())
}

fn identifier_words(text: &str) -> Vec<&str> {
    let mut graphemes = text.grapheme_indices(true).peekable();
    let mut words = Vec::new();
    let mut word_start = 0;
    let mut previous: Option<char> = None;
    while let Some((index, grapheme)) = graphemes.next() {
        let character = grapheme.chars().next().expect("字素至少包含一个字符");
        if !character.is_alphanumeric() {
            if previous.take().is_some() {
                words.push(&text[word_start..index]);
            }
            continue;
        }
        let follows_lowercase_or_digit =
            previous.is_some_and(|value| value.is_lowercase() || value.is_numeric());
        let follows_acronym = previous.is_some_and(char::is_uppercase)
            && graphemes
                .peek()
                .and_then(|(_, next)| next.chars().next())
                .is_some_and(char::is_lowercase);
        if character.is_uppercase() && (follows_lowercase_or_digit || follows_acronym) {
            words.push(&text[word_start..index]);
            word_start = index;
        } else if previous.is_none() {
            word_start = index;
        }
        previous = Some(character);
    }
    if previous.is_some() {
        words.push(&text[word_start..]);
    }
    words
}

fn join_identifier_words(text: &str, delimiter: &str) -> String {
    identifier_words(text)
        .into_iter()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(delimiter)
}

fn camel_case(text: &str, uppercase_first: bool) -> String {
    let mut words = identifier_words(text).into_iter();
    let mut output = String::new();
    if !uppercase_first {
        output = words.next().unwrap_or_default().to_lowercase();
    }
    for word in words {
        let mut characters = word.chars();
        let first = characters.next().expect("命名片段至少包含一个字符");
        output.extend(first.to_uppercase());
        output.push_str(&characters.as_str().to_lowercase());
    }
    output
}

pub(super) fn compare_natural(left: &str, right: &str) -> Ordering {
    let (mut left, mut right) = (left.as_bytes(), right.as_bytes());
    while let (Some((&left_byte, left_tail)), Some((&right_byte, right_tail))) =
        (left.split_first(), right.split_first())
    {
        let order = if left_byte.is_ascii_digit() && right_byte.is_ascii_digit() {
            let (left_number, next_left) = decimal_run(left);
            let (right_number, next_right) = decimal_run(right);
            (left, right) = (next_left, next_right);
            left_number
                .len()
                .cmp(&right_number.len())
                .then_with(|| left_number.cmp(right_number))
        } else {
            (left, right) = (left_tail, right_tail);
            left_byte.cmp(&right_byte)
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

fn decimal_run(text: &[u8]) -> (&[u8], &[u8]) {
    let end = text
        .iter()
        .position(|byte| !byte.is_ascii_digit())
        .unwrap_or(text.len());
    let (digits, rest) = text.split_at(end);
    let significant = digits
        .iter()
        .position(|&byte| byte != b'0')
        .unwrap_or(digits.len());
    (&digits[significant..], rest)
}

fn show_whitespace(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            ' ' => result.push('␠'),
            '\t' => result.push('␉'),
            '\n' => result.push('␊'),
            '\r' => result.push('␍'),
            '\u{000B}' => result.push('␋'),
            '\u{000C}' => result.push('␌'),
            character if character.is_whitespace() => {
                write!(result, "<U+{:04X}>", u32::from(character)).expect("写入字符串不会失败");
            }
            character => result.push(character),
        }
    }
    result
}

fn strip_ansi_styles(text: &str) -> String {
    static STYLES: OnceLock<Regex> = OnceLock::new();
    let styles = STYLES.get_or_init(|| {
        Regex::new(r"(?:\x1B\[|\u{009B})[0-9:;]*m").expect("固定的终端样式表达式有效")
    });
    styles.replace_all(text, "").into_owned()
}

pub(super) fn newline_pattern() -> &'static Regex {
    static NEWLINES: OnceLock<Regex> = OnceLock::new();
    NEWLINES.get_or_init(|| Regex::new(r"\r\n|\n|\r").expect("固定的换行表达式有效"))
}

pub(super) fn logical_newline_pattern() -> &'static Regex {
    static NEWLINES: OnceLock<Regex> = OnceLock::new();
    NEWLINES
        .get_or_init(|| Regex::new(r"\r\n|[\r\n\u{2028}\u{2029}]").expect("固定的换行表达式有效"))
}

fn limit_empty_lines(text: &str, limit: usize) -> String {
    let mut result = String::with_capacity(text.len());
    let mut start = 0;
    let mut consecutive_blanks = 0;
    let line_ends = newline_pattern()
        .find_iter(text)
        .map(|newline| (newline.start(), newline.end()))
        .chain(std::iter::once((text.len(), text.len())));
    for (content_end, end) in line_ends {
        let blank = text[start..content_end].trim().is_empty();
        consecutive_blanks = if blank { consecutive_blanks + 1 } else { 0 };
        if consecutive_blanks <= limit {
            result.push_str(&text[start..end]);
        }
        start = end;
    }
    result
}

fn is_line_break_positions_csv_operation(operation: &str) -> bool {
    operation.eq_ignore_ascii_case("换行位置CSV")
        || operation.eq_ignore_ascii_case("line-break-positions-csv")
}

fn line_break_positions_csv(text: &str) -> Result<String, TextError> {
    if text.is_empty() {
        return Err(TextError::MissingText);
    }
    let mut csv = String::from("行号,换行类型,字节位置,码位位置");
    let mut byte_end = 0;
    let mut codepoints = 0;
    for (index, line_break) in logical_newline_pattern().find_iter(text).enumerate() {
        let label = match line_break.as_str() {
            "\r\n" => "CRLF",
            "\n" => "LF",
            "\r" => "CR",
            "\u{2028}" => "LS",
            "\u{2029}" => "PS",
            _ => unreachable!("只匹配支持的换行符"),
        };
        codepoints += text[byte_end..line_break.start()].chars().count();
        let fields = [
            (index + 1).to_string(),
            label.to_owned(),
            (line_break.start() + 1).to_string(),
            (codepoints + 1).to_string(),
        ];
        append_bounded_csv_row(
            &mut csv,
            fields.iter().map(String::as_str),
            TextError::ResultTooLarge,
        )?;
        codepoints += line_break.as_str().chars().count();
        byte_end = line_break.end();
    }
    Ok(csv)
}

fn count_line_endings(text: &str) -> String {
    let (mut crlf, mut lf, mut cr) = (0, 0, 0);
    for newline in newline_pattern()
        .find_iter(text)
        .map(|found| found.as_str())
    {
        match newline {
            "\r\n" => crlf += 1,
            "\n" => lf += 1,
            "\r" => cr += 1,
            _ => unreachable!("只匹配三种换行符"),
        }
    }
    format!("CRLF {crlf} · LF {lf} · CR {cr}")
}

fn convert_line_endings(input: &str) -> Result<String, TextError> {
    let (target, text) = input
        .trim_start()
        .split_once(char::is_whitespace)
        .ok_or(TextError::InvalidLineEnding)?;
    let replacement = match target.to_ascii_lowercase().as_str() {
        "lf" => "\n",
        "crlf" => "\r\n",
        _ => return Err(TextError::InvalidLineEnding),
    };
    Ok(newline_pattern()
        .replace_all(text_payload(text)?, replacement)
        .into_owned())
}

fn tab_width_and_text(input: &str) -> Result<(usize, &str), TextError> {
    let input = input.trim_start();
    let (width, _) = input
        .split_once(char::is_whitespace)
        .ok_or(TextError::InvalidTabWidth)?;
    let text = &input[width.len()..];
    let text = text
        .strip_prefix("\r\n")
        .or_else(|| text.strip_prefix(char::is_whitespace))
        .ok_or(TextError::MissingText)?;
    let width = width
        .parse::<usize>()
        .ok()
        .filter(|width| *width > 0)
        .ok_or(TextError::InvalidTabWidth)?;
    Ok((width, text))
}

fn expand_text_tabs(input: &str, measure: impl Fn(&str) -> usize) -> Result<String, TextError> {
    let (width, text) = tab_width_and_text(input)?;
    let mut result = String::with_capacity(text.len().min(MAX_EXPANDED_TEXT_BYTES));
    let mut column = 0;
    let mut run_start = 0;
    let separators = text.match_indices(['\t', '\r', '\n', '\u{2028}', '\u{2029}']);
    for (index, separator) in separators.chain(std::iter::once((text.len(), ""))) {
        let run = &text[run_start..index];
        if separator == "\t" {
            column += measure(run);
            let spaces = width - column % width;
            if run.len().saturating_add(spaces) > MAX_EXPANDED_TEXT_BYTES - result.len() {
                return Err(TextError::ResultTooLarge);
            }
            result.push_str(run);
            result.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            if run.len() + separator.len() > MAX_EXPANDED_TEXT_BYTES - result.len() {
                return Err(TextError::ResultTooLarge);
            }
            result.push_str(run);
            result.push_str(separator);
            column = 0;
        }
        run_start = index + separator.len();
    }
    Ok(result)
}

fn convert_line_indent(input: &str, use_tabs: bool) -> Result<String, TextError> {
    let (width, text) = tab_width_and_text(input)?;
    let mut result = String::with_capacity(text.len().min(MAX_EXPANDED_TEXT_BYTES));
    let mut start = 0;
    let endings = logical_newline_pattern()
        .find_iter(text)
        .map(|ending| (ending.start(), ending.end()))
        .chain(std::iter::once((text.len(), text.len())));
    for (line_end, next) in endings {
        let line = &text[start..line_end];
        let indent = leading_ascii_indent(line);
        let (tabs, spaces) = tab_stops_in_indent(indent, width);
        let rest = &text[start + indent.len()..next];
        let (tabs, spaces) = if use_tabs {
            (tabs, spaces)
        } else {
            let columns = indent_columns(tabs, spaces, width)?;
            if columns.saturating_add(rest.len()) > MAX_EXPANDED_TEXT_BYTES - result.len() {
                return Err(TextError::ResultTooLarge);
            }
            (0, columns)
        };
        result.extend(std::iter::repeat_n('\t', tabs));
        result.extend(std::iter::repeat_n(' ', spaces));
        result.push_str(rest);
        start = next;
    }
    Ok(result)
}

fn leading_ascii_indent(line: &str) -> &str {
    let content = line.trim_start_matches([' ', '\t']);
    &line[..line.len() - content.len()]
}

fn tab_stops_in_indent(indent: &str, width: usize) -> (usize, usize) {
    let mut tabs = 0;
    let mut spaces = 0;
    for byte in indent.bytes() {
        if byte == b'\t' || spaces + 1 == width {
            tabs += 1;
            spaces = 0;
        } else {
            spaces += 1;
        }
    }
    (tabs, spaces)
}

fn indent_columns(stops: usize, tail: usize, width: usize) -> Result<usize, TextError> {
    stops
        .checked_mul(width)
        .and_then(|columns| columns.checked_add(tail))
        .ok_or(TextError::ResultTooLarge)
}

fn common_line_affix(text: &str, suffix: bool) -> String {
    let mut lines = text.lines();
    let mut common = lines.next().unwrap_or_default();
    for line in lines {
        let length = if suffix {
            matching_grapheme_bytes(common.graphemes(true).rev().zip(line.graphemes(true).rev()))
        } else {
            matching_grapheme_bytes(common.graphemes(true).zip(line.graphemes(true)))
        };
        common = if suffix {
            &common[common.len() - length..]
        } else {
            &common[..length]
        };
        if common.is_empty() {
            break;
        }
    }
    common.to_owned()
}

fn matching_grapheme_bytes<'a>(pairs: impl Iterator<Item = (&'a str, &'a str)>) -> usize {
    pairs
        .take_while(|(a, b)| a == b)
        .map(|(grapheme, _)| grapheme.len())
        .sum()
}

fn remove_common_indent(text: &str) -> String {
    let mut indents = text.lines().filter_map(|line| {
        let content = line.trim_start_matches([' ', '\t']);
        (!content.is_empty()).then_some(&line[..line.len() - content.len()])
    });
    let Some(mut common) = indents.next() else {
        return text.to_owned();
    };
    for indent in indents {
        let length = common
            .bytes()
            .zip(indent.bytes())
            .take_while(|(left, right)| left == right)
            .count();
        if length == 0 {
            return text.to_owned();
        }
        common = &common[..length];
    }
    text.split_inclusive('\n')
        .map(|line| line.strip_prefix(common).unwrap_or(line))
        .collect()
}

fn sort_numeric_lines(text: &str, descending: bool) -> Result<String, TextError> {
    let mut values = text
        .lines()
        .map(|line| {
            parse_fraction_literal(line)
                .map(|value| (value, line))
                .map_err(|_| TextError::InvalidNumberLine)
        })
        .collect::<Result<Vec<_>, _>>()?;
    values.sort_by(|(left, _), (right, _)| {
        if descending {
            right.cmp(left)
        } else {
            left.cmp(right)
        }
    });
    Ok(values
        .into_iter()
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join("\n"))
}

fn count_lines(text: &str) -> String {
    frequency_counts(text.lines())
        .into_iter()
        .map(|(line, count)| format!("{count}\t{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn count_graphemes(text: &str) -> String {
    let graphemes = text
        .graphemes(true)
        .filter(|grapheme| !grapheme.chars().all(char::is_whitespace));
    frequency_csv("字符", graphemes)
}

fn frequency_csv<'a>(header: &str, items: impl Iterator<Item = &'a str>) -> String {
    let mut result = format!("{header},次数");
    for (item, count) in frequency_counts(items) {
        write!(result, "\r\n{},{count}", csv_cell(item)).expect("写入 String 不会出错");
    }
    result
}

fn frequency_counts<'a>(items: impl Iterator<Item = &'a str>) -> Vec<(&'a str, usize)> {
    let mut indices = HashMap::new();
    let mut counts = Vec::new();
    for item in items {
        let index = *indices.entry(item).or_insert_with(|| {
            counts.push((item, 0usize));
            counts.len() - 1
        });
        counts[index].1 += 1;
    }
    counts.sort_by_key(|&(_, count)| Reverse(count));
    counts
}

fn encode_hex_units<T: std::fmt::UpperHex>(units: impl Iterator<Item = T>, width: usize) -> String {
    let mut encoded = String::new();
    for unit in units {
        if !encoded.is_empty() {
            encoded.push(' ');
        }
        write!(encoded, "{unit:0width$X}").expect("写入 String 不会出错");
    }
    encoded
}

fn decode_utf8_bytes(text: &str) -> Result<String, TextError> {
    decoded_utf8(decode_hex_units(text, 2, TextError::InvalidHexBytes)?)
}

fn decode_utf16_units(text: &str) -> Result<String, TextError> {
    let units = decode_hex_units(text, 4, TextError::InvalidHexUtf16Units)?;
    decoded_text(String::from_utf16(&units).map_err(|_| TextError::InvalidUtf16)?)
}

fn decode_hex_units<T: TryFrom<u16>>(
    text: &str,
    width: usize,
    invalid: TextError,
) -> Result<Vec<T>, TextError> {
    let mut units = Vec::with_capacity(text.len() / width);
    for group in text.split_whitespace() {
        let digits = group
            .strip_prefix("0x")
            .or_else(|| group.strip_prefix("0X"))
            .unwrap_or(group);
        if digits.is_empty()
            || !digits.len().is_multiple_of(width)
            || !digits.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(invalid);
        }
        for chunk in digits.as_bytes().chunks_exact(width) {
            let chunk = std::str::from_utf8(chunk).expect("十六进制数字为 ASCII");
            let value = u16::from_str_radix(chunk, 16).map_err(|_| invalid)?;
            units.push(T::try_from(value).map_err(|_| invalid)?);
        }
    }
    Ok(units)
}

fn encode_code_points(text: &str) -> String {
    let mut encoded = String::new();
    for character in text.chars() {
        if !encoded.is_empty() {
            encoded.push(' ');
        }
        write!(encoded, "U+{:04X}", u32::from(character)).expect("写入 String 不会出错");
    }
    encoded
}

pub(super) enum UnicodeForm {
    Nfc,
    Nfd,
    Nfkc,
    Nfkd,
}

impl UnicodeForm {
    pub(super) fn parse(form: &str) -> Option<Self> {
        match form.trim().to_ascii_uppercase().as_str() {
            "NFC" => Some(Self::Nfc),
            "NFD" => Some(Self::Nfd),
            "NFKC" => Some(Self::Nfkc),
            "NFKD" => Some(Self::Nfkd),
            _ => None,
        }
    }

    pub(super) fn normalize(&self, text: &str) -> String {
        match self {
            Self::Nfc => text.nfc().collect(),
            Self::Nfd => text.nfd().collect(),
            Self::Nfkc => text.nfkc().collect(),
            Self::Nfkd => text.nfkd().collect(),
        }
    }
}

fn normalize_unicode(input: &str) -> Result<String, TextError> {
    let (form, text) = input
        .trim_start()
        .split_once(char::is_whitespace)
        .ok_or(TextError::UnicodeNormalizationArguments)?;
    let form = UnicodeForm::parse(form).ok_or(TextError::UnicodeNormalizationArguments)?;
    let normalized = form.normalize(text_payload(text)?);
    if normalized.len() > MAX_EXPANDED_TEXT_BYTES {
        return Err(TextError::ResultTooLarge);
    }
    Ok(normalized)
}

fn strip_latin_accents(text: &str) -> String {
    if text.is_ascii() {
        return text.to_owned();
    }
    static LATIN_RUN: OnceLock<Regex> = OnceLock::new();
    LATIN_RUN
        .get_or_init(|| {
            Regex::new(r"(?:[\p{Script=Latin}&&\p{L}]\p{M}*)+").expect("拉丁字母正则有效")
        })
        .replace_all(text, |matched: &regex::Captures<'_>| {
            matched[0]
                .nfd()
                .filter(|character| canonical_combining_class(*character) == 0)
                .collect::<String>()
        })
        .into_owned()
}

fn numbered_text_lines<'text>(
    text: &'text str,
    newlines: &'static Regex,
) -> impl Iterator<Item = (usize, &'text str)> + 'text {
    let mut lines = newlines.split(text).enumerate().peekable();
    std::iter::from_fn(move || {
        let (index, line) = lines.next()?;
        (lines.peek().is_some() || !line.is_empty()).then_some((index, line))
    })
}

fn number_lines_csv(input: &str) -> Result<String, TextError> {
    let ((start, step), text) =
        json_argument_and_tail::<(i64, i64)>(input).ok_or(TextError::InvalidLineNumbering)?;
    let text = text_payload(text)?;
    if text.is_empty() {
        return Err(TextError::MissingText);
    }
    let mut csv = String::from("编号,原文");
    for (index, line) in numbered_text_lines(text, logical_newline_pattern()) {
        let number = i128::from(start) + i128::from(step) * index as i128;
        let number = i64::try_from(number)
            .map_err(|_| TextError::LineNumberOverflow)?
            .to_string();
        append_bounded_csv_row(
            &mut csv,
            [number.as_str(), line].into_iter(),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(csv)
}

struct TextLineCount {
    first_line: usize,
    count: usize,
}

fn count_text_lines(text: &str) -> Result<HashMap<&str, TextLineCount>, TextError> {
    let mut counts = HashMap::new();
    for (index, line) in numbered_text_lines(text, logical_newline_pattern()) {
        if line.contains('\0') {
            return Err(TextError::NullCharacter);
        }
        let group = counts.entry(line).or_insert(TextLineCount {
            first_line: index + 1,
            count: 0,
        });
        group.count += 1;
    }
    Ok(counts)
}

fn duplicate_line_positions_csv(input: &str) -> Result<String, TextError> {
    let text = text_payload(input)?;
    let counts = count_text_lines(text)?;
    let mut csv = String::from("原行号,次数,原文");
    for (index, line) in numbered_text_lines(text, logical_newline_pattern()) {
        let count = counts[line].count;
        if count > 1 {
            let number = (index + 1).to_string();
            let count = count.to_string();
            append_bounded_csv_row(
                &mut csv,
                [number.as_str(), count.as_str(), line].into_iter(),
                TextError::ResultTooLarge,
            )?;
        }
    }
    Ok(csv)
}

fn line_frequencies_csv(input: &str) -> Result<String, TextError> {
    let text = text_payload(input)?;
    let mut groups: Vec<_> = count_text_lines(text)?.into_iter().collect();
    groups.sort_unstable_by_key(|(_, group)| (Reverse(group.count), group.first_line));

    let mut csv = String::from("次数,首行号,原文");
    for (line, group) in groups {
        let count = group.count.to_string();
        let first_line = group.first_line.to_string();
        append_bounded_csv_row(
            &mut csv,
            [count.as_str(), first_line.as_str(), line].into_iter(),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(csv)
}

fn count_consecutive_lines_csv(input: &str) -> Result<String, TextError> {
    let text = text_payload(input)?;
    if text.is_empty() {
        return Err(TextError::MissingText);
    }
    let mut lines = numbered_text_lines(text, logical_newline_pattern()).peekable();
    let mut csv = String::from("起始行,次数,原文");
    while let Some((index, line)) = lines.next() {
        if line.contains('\0') {
            return Err(TextError::NullCharacter);
        }
        let mut count = 1;
        while lines.next_if(|&(_, next)| next == line).is_some() {
            count += 1;
        }
        let start = (index + 1).to_string();
        let count = count.to_string();
        append_bounded_csv_row(
            &mut csv,
            [start.as_str(), count.as_str(), line].into_iter(),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(csv)
}

fn is_paragraphs_csv_operation(operation: &str) -> bool {
    operation.eq_ignore_ascii_case("空行分段CSV")
        || operation.eq_ignore_ascii_case("paragraphs-csv")
}

fn paragraphs_csv(text: &str) -> Result<String, TextError> {
    if text.is_empty() {
        return Err(TextError::MissingText);
    }
    if text.contains('\0') {
        return Err(TextError::NullCharacter);
    }
    let mut lines = logical_newline_pattern()
        .find_iter(text)
        .map(|newline| (newline.start(), newline.end()))
        .chain(std::iter::once((text.len(), text.len())))
        .scan(0, |start, (end, next)| {
            let range = *start..end;
            *start = next;
            Some(range)
        })
        .enumerate()
        .peekable();
    let mut csv = String::from("段号,起始行,结束行,原文");
    let mut paragraph = 0;
    while let Some((first, range)) = lines.next() {
        if text[range.clone()].trim().is_empty() {
            continue;
        }
        let mut last = first;
        let mut end = range.end;
        while let Some((index, line)) =
            lines.next_if(|(_, line)| !text[line.clone()].trim().is_empty())
        {
            last = index;
            end = line.end;
        }
        paragraph += 1;
        let fields = [paragraph, first + 1, last + 1].map(|number| number.to_string());
        append_bounded_csv_row(
            &mut csv,
            fields
                .iter()
                .map(String::as_str)
                .chain([&text[range.start..end]]),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(csv)
}

fn is_unusual_whitespace_csv_operation(operation: &str) -> bool {
    operation.eq_ignore_ascii_case("特殊空白CSV")
        || operation.eq_ignore_ascii_case("unusual-whitespace-csv")
}

fn is_default_ignorable_csv_operation(operation: &str) -> bool {
    operation.eq_ignore_ascii_case("默认忽略字符CSV")
        || operation.eq_ignore_ascii_case("default-ignorable-csv")
}

fn character_positions_csv(
    text: &str,
    header: &str,
    matches: impl Fn(char) -> bool,
) -> Result<String, TextError> {
    if text.is_empty() {
        return Err(TextError::MissingText);
    }
    let mut csv = String::from(header);
    for (line_index, line) in numbered_text_lines(text, logical_newline_pattern()) {
        for (column_index, character) in line.chars().enumerate() {
            if !matches(character) {
                continue;
            }
            let fields = [
                (line_index + 1).to_string(),
                (column_index + 1).to_string(),
                format!("U+{:04X}", u32::from(character)),
            ];
            append_bounded_csv_row(
                &mut csv,
                fields.iter().map(String::as_str),
                TextError::ResultTooLarge,
            )?;
        }
    }
    Ok(csv)
}

fn is_line_end_whitespace_csv_operation(operation: &str) -> bool {
    operation.eq_ignore_ascii_case("行尾空白CSV")
        || operation.eq_ignore_ascii_case("trailing-whitespace-csv")
}

fn line_end_whitespace_csv(text: &str) -> Result<String, TextError> {
    if text.is_empty() {
        return Err(TextError::MissingText);
    }
    let mut csv = String::from("行号,起始列,空白码位数,空白字符");
    for (index, line) in numbered_text_lines(text, logical_newline_pattern()) {
        let content = line.trim_end();
        let trailing = &line[content.len()..];
        if trailing.is_empty() {
            continue;
        }
        let fields = [
            (index + 1).to_string(),
            (content.chars().count() + 1).to_string(),
            trailing.chars().count().to_string(),
            show_whitespace(trailing),
        ];
        append_bounded_csv_row(
            &mut csv,
            fields.iter().map(String::as_str),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(csv)
}

fn line_lengths_csv(text: &str) -> Result<String, TextError> {
    if text.is_empty() {
        return Err(TextError::MissingText);
    }
    let mut csv = String::from("行号,字素簇,码位,UTF-16单元,UTF-8字节");
    for (index, line) in numbered_text_lines(text, newline_pattern()) {
        let fields = [
            index + 1,
            line.graphemes(true).count(),
            line.chars().count(),
            line.encode_utf16().count(),
            line.len(),
        ]
        .map(|value| value.to_string());
        append_bounded_csv_row(
            &mut csv,
            fields.iter().map(String::as_str),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(csv)
}

fn display_width_csv(input: &str) -> Result<String, TextError> {
    let (tab_width, text) = tab_width_and_text(input)?;
    if text.is_empty() {
        return Err(TextError::MissingText);
    }
    let mut csv = String::from("行号,显示列宽");
    for (index, line) in numbered_text_lines(text, logical_newline_pattern()) {
        let mut runs = line.split('\t');
        let mut columns = runs.next().map_or(0, UnicodeWidthStr::width);
        for run in runs {
            let padding = tab_width - columns % tab_width;
            columns = columns
                .checked_add(padding)
                .and_then(|columns| columns.checked_add(run.width()))
                .ok_or(TextError::ResultTooLarge)?;
        }
        let fields = [(index + 1).to_string(), columns.to_string()];
        append_bounded_csv_row(
            &mut csv,
            fields.iter().map(String::as_str),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(csv)
}

fn is_indent_width_csv_operation(operation: &str) -> bool {
    operation.eq_ignore_ascii_case("缩进列宽CSV")
        || operation.eq_ignore_ascii_case("indent-width-csv")
}

fn indent_width_csv(input: &str) -> Result<String, TextError> {
    let (width, text) = tab_width_and_text(input)?;
    if text.is_empty() {
        return Err(TextError::MissingText);
    }
    let mut csv = String::from("行号,缩进列宽,空格数,制表符数");
    for (index, line) in numbered_text_lines(text, logical_newline_pattern()) {
        let indent = leading_ascii_indent(line);
        let (stops, tail) = tab_stops_in_indent(indent, width);
        let columns = indent_columns(stops, tail, width)?;
        let tabs = indent.bytes().filter(|byte| *byte == b'\t').count();
        let fields = [index + 1, columns, indent.len() - tabs, tabs].map(|value| value.to_string());
        append_bounded_csv_row(
            &mut csv,
            fields.iter().map(String::as_str),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(csv)
}

fn report_character(character: char) -> String {
    if character.is_whitespace() {
        show_whitespace(character.encode_utf8(&mut [0; 4]))
    } else {
        character.escape_debug().to_string()
    }
}

fn codepoint_table(text: &str) -> Result<String, TextError> {
    let mut result = "序号,字节位置,字符,码位,UTF-8,UTF-16".to_owned();
    for (index, (offset, character)) in text.char_indices().enumerate() {
        let mut bytes = [0; 4];
        let scalar = character.encode_utf8(&mut bytes);
        let fields = [
            (index + 1).to_string(),
            (offset + 1).to_string(),
            report_character(character),
            encode_code_points(scalar),
            encode_hex_units(scalar.bytes(), 2),
            encode_hex_units(scalar.encode_utf16(), 4),
        ];
        append_bounded_csv_row(
            &mut result,
            fields.iter().map(String::as_str),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(result)
}

fn decode_json_string(text: &str) -> Result<String, TextError> {
    let decoded: String =
        serde_json::from_str(text.trim()).map_err(|_| TextError::InvalidJsonString)?;
    if decoded.contains('\0') {
        return Err(TextError::NullCharacter);
    }
    Ok(decoded)
}

fn markdown_headings_csv(text: &str) -> Result<String, TextError> {
    let mut result = String::from("行号,级别,标题");
    let mut fence = None;
    for (index, line) in newline_pattern().split(text).enumerate() {
        let content = line.trim_start_matches(' ');
        if line.len() - content.len() > 3 {
            continue;
        }
        let Some(&marker) = content.as_bytes().first() else {
            continue;
        };
        if !matches!(marker, b'#' | b'~' | b'`') {
            continue;
        }
        let count = content.bytes().take_while(|&byte| byte == marker).count();
        let rest = &content[count..];
        if let Some((opening_marker, opening_count)) = fence {
            if marker == opening_marker
                && count >= opening_count
                && rest.trim_matches([' ', '\t']).is_empty()
            {
                fence = None;
            }
            continue;
        }
        if marker != b'#' {
            if count >= 3 && (marker == b'~' || !rest.contains('`')) {
                fence = Some((marker, count));
            }
            continue;
        }
        if count > 6 || (!rest.is_empty() && !rest.starts_with([' ', '\t'])) {
            continue;
        }
        let content = rest.trim_end_matches([' ', '\t']);
        let before_closing = content.trim_end_matches('#');
        let title = if before_closing.ends_with([' ', '\t']) {
            before_closing
        } else {
            content
        };
        let line_number = (index + 1).to_string();
        let level = count.to_string();
        let title = title.trim_matches([' ', '\t']);
        append_bounded_csv_row(
            &mut result,
            [line_number.as_str(), level.as_str(), title].into_iter(),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(result)
}

fn escape_markdown(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_ascii_punctuation() {
            result.push('\\');
        }
        result.push(character);
    }
    result
}

fn unescape_markdown(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\\' && characters.peek().is_some_and(char::is_ascii_punctuation) {
            result.push(characters.next().expect("下一个字符已检查"));
        } else {
            result.push(character);
        }
    }
    result
}

fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn unescape_html(text: &str) -> String {
    let mut decoded = String::with_capacity(text.len());
    let mut remaining = text;
    while let Some((before, reference)) = remaining.split_once('&') {
        decoded.push_str(before);
        let character = reference
            .find(['&', ';'])
            .filter(|&end| reference.as_bytes()[end] == b';')
            .and_then(|end| html_reference(&reference[..end]).map(|ch| (ch, end)));
        remaining = if let Some((ch, end)) = character {
            decoded.push(ch);
            &reference[end + 1..]
        } else {
            decoded.push('&');
            reference
        };
    }
    decoded.push_str(remaining);
    decoded
}

fn html_reference(reference: &str) -> Option<char> {
    const C1_REFERENCES: [u32; 32] = [
        0x20ac, 0x0081, 0x201a, 0x0192, 0x201e, 0x2026, 0x2020, 0x2021, 0x02c6, 0x2030, 0x0160,
        0x2039, 0x0152, 0x008d, 0x017d, 0x008f, 0x0090, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022,
        0x2013, 0x2014, 0x02dc, 0x2122, 0x0161, 0x203a, 0x0153, 0x009d, 0x017e, 0x0178,
    ];
    Some(match reference {
        "amp" | "AMP" => '&',
        "lt" | "LT" => '<',
        "gt" | "GT" => '>',
        "quot" | "QUOT" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => {
            let number = reference.strip_prefix('#')?;
            let (radix, digits) = number
                .strip_prefix(['x', 'X'])
                .map_or((10, number), |digits| (16, digits));
            if digits.is_empty() || !digits.chars().all(|ch| ch.is_digit(radix)) {
                return None;
            }
            let value = u32::from_str_radix(digits, radix).unwrap_or(u32::MAX);
            let value = match value {
                0 => 0xfffd,
                0x80..=0x9f => C1_REFERENCES[(value - 0x80) as usize],
                _ => value,
            };
            char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER)
        }
    })
}

fn decode_code_points(text: &str) -> Result<String, TextError> {
    text.split_whitespace()
        .map(|code| {
            let digits = code
                .strip_prefix("U+")
                .or_else(|| code.strip_prefix("u+"))
                .ok_or(TextError::InvalidCodePoint)?;
            if !(1..=6).contains(&digits.len())
                || !digits.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(TextError::InvalidCodePoint);
            }
            let character = u32::from_str_radix(digits, 16)
                .ok()
                .and_then(char::from_u32)
                .ok_or(TextError::InvalidCodePoint)?;
            if character == '\0' {
                return Err(TextError::NullCharacter);
            }
            Ok(character)
        })
        .collect()
}

const fn crc_table(reflected_polynomial: u32) -> [u32; 256] {
    let mut table = [0; 256];
    let mut index = 0;
    while index < table.len() {
        let mut remainder = index as u32;
        let mut bits = 0;
        while bits < 8 {
            let correction = if remainder & 1 == 0 {
                0
            } else {
                reflected_polynomial
            };
            remainder = (remainder >> 1) ^ correction;
            bits += 1;
        }
        table[index] = remainder;
        index += 1;
    }
    table
}

fn crc32(bytes: &[u8], table: &[u32; 256]) -> u32 {
    let mut remainder = u32::MAX;
    for &byte in bytes {
        let index = usize::from(remainder as u8 ^ byte);
        remainder = (remainder >> 8) ^ table[index];
    }
    !remainder
}

fn decode_base64(
    text: &str,
    padded: &GeneralPurpose,
    unpadded: &GeneralPurpose,
) -> Result<String, TextError> {
    let encoded: Vec<_> = text
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    let decoder = if encoded.ends_with(b"=") {
        padded
    } else {
        unpadded
    };
    let bytes = decoder
        .decode(encoded)
        .map_err(|_| TextError::InvalidBase64)?;
    decoded_utf8(bytes)
}

#[derive(Clone, Copy)]
enum Base32Alphabet {
    Standard,
    ExtendedHex,
}

impl Base32Alphabet {
    fn symbols(self) -> &'static [u8; 32] {
        match self {
            Self::Standard => b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567",
            Self::ExtendedHex => b"0123456789ABCDEFGHIJKLMNOPQRSTUV",
        }
    }

    fn digit(self, symbol: u8) -> Result<u8, TextError> {
        match (self, symbol.to_ascii_uppercase()) {
            (Self::Standard, upper @ b'A'..=b'Z') => Ok(upper - b'A'),
            (Self::Standard, digit @ b'2'..=b'7') => Ok(digit - b'2' + 26),
            (Self::ExtendedHex, digit @ b'0'..=b'9') => Ok(digit - b'0'),
            (Self::ExtendedHex, upper @ b'A'..=b'V') => Ok(upper - b'A' + 10),
            _ => Err(TextError::InvalidBase32),
        }
    }
}

fn encode_base32(bytes: &[u8], alphabet: Base32Alphabet) -> String {
    let letters = alphabet.symbols();
    let mut encoded = String::with_capacity(bytes.len().div_ceil(5) * 8);
    for block in bytes.chunks(5) {
        let bits = block.len() * 8;
        let word = block
            .iter()
            .fold(0_u64, |word, &byte| (word << 8) | u64::from(byte));
        let word = word << (40 - bits);
        let symbols = bits.div_ceil(5);
        for index in 0..symbols {
            let digit = ((word >> (35 - 5 * index)) & 31) as usize;
            encoded.push(char::from(letters[digit]));
        }
        encoded.extend(std::iter::repeat_n('=', 8 - symbols));
    }
    encoded
}

fn decode_base32(text: &str, alphabet: Base32Alphabet) -> Result<String, TextError> {
    let encoded: Vec<_> = text
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    let data_end = encoded
        .iter()
        .position(|&byte| byte == b'=')
        .unwrap_or(encoded.len());
    let expected_padding = match data_end % 8 {
        0 => 0,
        2 => 6,
        4 => 4,
        5 => 3,
        7 => 1,
        _ => return Err(TextError::InvalidBase32),
    };
    let (data, padding) = encoded.split_at(data_end);
    if !padding.is_empty()
        && (padding.len() != expected_padding || !padding.iter().all(|&byte| byte == b'='))
    {
        return Err(TextError::InvalidBase32);
    }
    let mut decoded = Vec::with_capacity(data.len() / 8 * 5 + data.len() % 8 * 5 / 8);
    for block in data.chunks(8) {
        let mut word = 0_u64;
        for &symbol in block {
            let digit = alphabet.digit(symbol)?;
            word = (word << 5) | u64::from(digit);
        }
        let bits = block.len() * 5;
        let unused = bits % 8;
        if word & ((1 << unused) - 1) != 0 {
            return Err(TextError::InvalidBase32);
        }
        for index in (0..bits / 8).rev() {
            decoded.push((word >> (8 * index + unused)) as u8);
        }
    }
    decoded_utf8(decoded)
}

fn decoded_utf8(bytes: Vec<u8>) -> Result<String, TextError> {
    decoded_text(String::from_utf8(bytes).map_err(|_| TextError::InvalidUtf8)?)
}

fn decoded_text(result: String) -> Result<String, TextError> {
    if result.contains('\0') {
        return Err(TextError::NullCharacter);
    }
    Ok(result)
}

fn replacement_argument(input: &str) -> Result<(String, &str), TextError> {
    let input = input.trim_start();
    let (operand, rest) = if let Some(quoted) = input.strip_prefix('“') {
        let (operand, rest) = quoted
            .split_once('”')
            .ok_or(TextError::IncompleteReplacement)?;
        (operand.to_owned(), rest)
    } else {
        let mut values = serde_json::Deserializer::from_str(input).into_iter::<String>();
        let operand = values
            .next()
            .ok_or(TextError::IncompleteReplacement)?
            .map_err(|error| {
                if error.is_eof() {
                    TextError::IncompleteReplacement
                } else {
                    TextError::InvalidReplacementArguments
                }
            })?;
        (operand, &input[values.byte_offset()..])
    };
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return Err(TextError::InvalidReplacementArguments);
    }
    Ok((operand, rest))
}

fn text_operand(input: &str) -> Result<(String, &str), TextError> {
    replacement_argument(input).map_err(|error| match error {
        TextError::IncompleteReplacement => TextError::IncompleteTextArgument,
        TextError::InvalidReplacementArguments => TextError::InvalidTextArgument,
        _ => error,
    })
}

fn quoted_text_argument(input: &str) -> Result<(String, &str), TextError> {
    let (argument, rest) = text_operand(input)?;
    let text = text_payload(rest).map_err(|error| match error {
        TextError::MissingText => TextError::IncompleteTextArgument,
        _ => error,
    })?;
    if argument.contains('\0') {
        return Err(TextError::NullCharacter);
    }
    Ok((argument, text))
}

fn join_lines(input: &str) -> Result<String, TextError> {
    let (delimiter, text) = quoted_text_argument(input)?;
    let lines: Vec<_> = text.lines().collect();
    let content_bytes = lines.iter().map(|line| line.len()).sum::<usize>();
    let delimiter_bytes = delimiter
        .len()
        .saturating_mul(lines.len().saturating_sub(1));
    if content_bytes.saturating_add(delimiter_bytes) > MAX_EXPANDED_TEXT_BYTES {
        return Err(TextError::ResultTooLarge);
    }
    Ok(lines.join(&delimiter))
}

fn decorate_lines(input: &str, prepend: bool) -> Result<String, TextError> {
    let (decoration, text) = quoted_text_argument(input)?;
    let lines: Vec<_> = text.lines().collect();
    let content_bytes = lines.iter().map(|line| line.len()).sum::<usize>();
    let result_bytes = content_bytes
        .saturating_add(lines.len().saturating_sub(1))
        .saturating_add(decoration.len().saturating_mul(lines.len()));
    if result_bytes > MAX_EXPANDED_TEXT_BYTES {
        return Err(TextError::ResultTooLarge);
    }
    let (prefix, suffix) = if prepend {
        (decoration.as_str(), "")
    } else {
        ("", decoration.as_str())
    };
    let mut result = String::with_capacity(result_bytes);
    for (index, line) in lines.into_iter().enumerate() {
        if index > 0 {
            result.push('\n');
        }
        result.push_str(prefix);
        result.push_str(line);
        result.push_str(suffix);
    }
    Ok(result)
}

#[derive(Clone, Copy)]
pub(super) enum TemplatePart<'a, T> {
    Literal(&'a str),
    Field(T),
}

#[derive(Clone, Copy)]
enum LineTemplateField {
    Line,
    Number,
}

pub(super) fn parse_template<'a, T, E: Copy>(
    template: &'a str,
    invalid: E,
    mut resolve: impl FnMut(&str) -> Result<T, E>,
) -> Result<Vec<TemplatePart<'a, T>>, E> {
    let mut parts = Vec::new();
    let mut rest = template;
    while let Some(index) = rest.find(['{', '}']) {
        let (literal, marker) = rest.split_at(index);
        if !literal.is_empty() {
            parts.push(TemplatePart::Literal(literal));
        }
        let (part, tail) = if let Some(tail) = marker.strip_prefix("{{") {
            (TemplatePart::Literal("{"), tail)
        } else if let Some(tail) = marker.strip_prefix("}}") {
            (TemplatePart::Literal("}"), tail)
        } else if let Some(field) = marker.strip_prefix('{') {
            let (name, tail) = field.split_once('}').ok_or(invalid)?;
            if name.is_empty() || name.contains('{') {
                return Err(invalid);
            }
            (TemplatePart::Field(resolve(name)?), tail)
        } else {
            return Err(invalid);
        };
        parts.push(part);
        rest = tail;
    }
    if !rest.is_empty() {
        parts.push(TemplatePart::Literal(rest));
    }
    Ok(parts)
}

fn apply_line_template(input: &str) -> Result<String, TextError> {
    let (template, text) = quoted_text_argument(input)?;
    let parts = parse_template(
        &template,
        TextError::InvalidLineTemplate,
        |name| match name {
            "行" => Ok(LineTemplateField::Line),
            "序号" => Ok(LineTemplateField::Number),
            _ => Err(TextError::InvalidLineTemplate),
        },
    )?;
    // 跳过空行中无输出的字段，让每次渲染迭代都消耗输出额度。
    let blank_parts: Vec<_> = parts
        .iter()
        .copied()
        .filter(|part| !matches!(part, TemplatePart::Field(LineTemplateField::Line)))
        .collect();
    let mut result = String::new();
    let mut append = |chunk: &str| {
        if result.len().saturating_add(chunk.len()) > MAX_EXPANDED_TEXT_BYTES {
            return Err(TextError::ResultTooLarge);
        }
        result.push_str(chunk);
        Ok(())
    };
    for (index, line) in text.lines().enumerate() {
        if index > 0 {
            append("\n")?;
        }
        let active_parts = if line.is_empty() {
            &blank_parts
        } else {
            &parts
        };
        let number = (index + 1).to_string();
        for part in active_parts {
            let chunk = match *part {
                TemplatePart::Literal(literal) => literal,
                TemplatePart::Field(LineTemplateField::Line) => line,
                TemplatePart::Field(LineTemplateField::Number) => number.as_str(),
            };
            append(chunk)?;
        }
    }
    Ok(result)
}

fn strip_line_decoration(input: &str, prefix: bool) -> Result<String, TextError> {
    let (decoration, text) = quoted_text_argument(input)?;
    let mut result = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let content = line.lines().next().unwrap_or_default();
        let remaining = if prefix {
            content.strip_prefix(decoration.as_str())
        } else {
            content.strip_suffix(decoration.as_str())
        };
        result.push_str(remaining.unwrap_or(content));
        result.push_str(&line[content.len()..]);
    }
    Ok(result)
}

#[derive(Clone, Copy)]
enum GraphemePosition {
    FromStart(NonZeroUsize),
    FromEnd(NonZeroUsize),
}

impl GraphemePosition {
    fn parse(input: &str) -> Result<Self, TextError> {
        if let Some(digits) = input.strip_prefix('-') {
            if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(TextError::InvalidGraphemeRange);
            }
            digits.parse().map(Self::FromEnd)
        } else {
            input.parse().map(Self::FromStart)
        }
        .map_err(|_| TextError::InvalidGraphemeRange)
    }
}

pub(super) struct GraphemeRange {
    start: GraphemePosition,
    end: GraphemePosition,
}

impl GraphemeRange {
    pub(super) fn parse(input: &str) -> Result<Self, TextError> {
        use GraphemePosition::{FromEnd, FromStart};

        let (start, end) = input
            .split_once("..")
            .or_else(|| {
                input
                    .split_once('-')
                    .filter(|(start, end)| !start.is_empty() && !end.starts_with('-'))
            })
            .unwrap_or((input, input));
        let start = GraphemePosition::parse(start)?;
        let end = GraphemePosition::parse(end)?;
        let reversed = match (start, end) {
            (FromStart(start), FromStart(end)) => start > end,
            (FromEnd(start), FromEnd(end)) => start < end,
            _ => false,
        };
        if reversed {
            return Err(TextError::InvalidGraphemeRange);
        }
        Ok(Self { start, end })
    }

    pub(super) fn slice<'a>(&self, text: &'a str) -> &'a str {
        use GraphemePosition::{FromEnd, FromStart};

        let count = match (self.start, self.end) {
            (FromStart(_), FromStart(_)) => 0,
            _ => text.graphemes(true).count(),
        };
        let start = match self.start {
            FromStart(position) => position.get() - 1,
            FromEnd(position) => count.saturating_sub(position.get()),
        };
        let end = match self.end {
            FromStart(position) => position.get(),
            FromEnd(position) => count.saturating_sub(position.get() - 1),
        };
        if start >= end {
            return "";
        }
        let mut graphemes = text.grapheme_indices(true);
        let Some((start_byte, _)) = graphemes.nth(start) else {
            return "";
        };
        let end_byte = graphemes
            .nth(end - start - 1)
            .map_or(text.len(), |(offset, _)| offset);
        &text[start_byte..end_byte]
    }
}

fn line_whitespace_trimmer(operation: &str) -> Option<fn(&str) -> &str> {
    if operation.eq_ignore_ascii_case("逐行去尾空白")
        || operation.eq_ignore_ascii_case("trim-line-ends")
    {
        Some(str::trim_end)
    } else if operation.eq_ignore_ascii_case("逐行去首空白")
        || operation.eq_ignore_ascii_case("trim-line-starts")
    {
        Some(str::trim_start)
    } else if operation.eq_ignore_ascii_case("逐行去两端空白")
        || operation.eq_ignore_ascii_case("trim-line-edges")
    {
        Some(str::trim)
    } else {
        None
    }
}

fn transform_line_slices(text: &str, newlines: &Regex, transform: impl Fn(&str) -> &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut cursor = 0;
    for newline in newlines.find_iter(text) {
        result.push_str(transform(&text[cursor..newline.start()]));
        result.push_str(newline.as_str());
        cursor = newline.end();
    }
    result.push_str(transform(&text[cursor..]));
    result
}

fn slice_line_graphemes(input: &str) -> Result<String, TextError> {
    let (range, text) = input
        .trim_start()
        .split_once(char::is_whitespace)
        .ok_or(TextError::InvalidGraphemeRange)?;
    let range = GraphemeRange::parse(range)?;
    let text = text_payload(text)?;
    Ok(transform_line_slices(text, newline_pattern(), |line| {
        range.slice(line)
    }))
}

pub(super) fn append_padded_text(
    result: &mut String,
    text: &str,
    fill: char,
    missing: usize,
    left: bool,
) {
    let padding = std::iter::repeat_n(fill, missing);
    if left {
        result.extend(padding);
        result.push_str(text);
    } else {
        result.push_str(text);
        result.extend(padding);
    }
}

fn pad_text_lines(input: &str, left: bool) -> Result<String, TextError> {
    let ((width, fill), text) =
        json_argument_and_tail::<(usize, char)>(input).ok_or(TextError::LinePaddingArguments)?;
    if width > MAX_PADDING_WIDTH || matches!(fill, '\0' | '\r' | '\n' | '\u{2028}' | '\u{2029}') {
        return Err(TextError::LinePaddingArguments);
    }
    let text = text_payload(text)?;
    let mut result = String::with_capacity(text.len().min(MAX_EXPANDED_TEXT_BYTES));
    let mut start = 0;
    let line_ends = logical_newline_pattern()
        .find_iter(text)
        .map(|newline| (newline.start(), newline.end()))
        .chain(std::iter::once((text.len(), text.len())));
    for (content_end, end) in line_ends {
        if start == end {
            break;
        }
        let line = &text[start..content_end];
        let missing = width.saturating_sub(TextLengthUnit::CodePoints.count(line));
        if result.len() + (end - start) + missing * fill.len_utf8() > MAX_EXPANDED_TEXT_BYTES {
            return Err(TextError::ResultTooLarge);
        }
        append_padded_text(&mut result, line, fill, missing, left);
        result.push_str(&text[content_end..end]);
        start = end;
    }
    Ok(result)
}

fn split_lines(input: &str) -> Result<String, TextError> {
    let (delimiter, text) = quoted_text_argument(input)?;
    if delimiter.is_empty() {
        return Err(TextError::EmptyDelimiter);
    }
    Ok(text.replace(&delimiter, "\n"))
}

#[derive(Clone, Copy)]
pub(super) enum TextWordMatch {
    All,
    Any,
    Exclude,
}

impl TextWordMatch {
    fn matches(self, line: &str, words: &[&str]) -> bool {
        if words.is_empty() {
            return true;
        }
        let key = search_key(line);
        let contains = |&word: &&str| key.contains(word);
        match self {
            Self::All => words.iter().all(contains),
            Self::Any => words.iter().any(contains),
            Self::Exclude => !words.iter().any(contains),
        }
    }
}

fn search_text_lines(input: &str, mode: TextWordMatch) -> Result<String, TextError> {
    let (query, text) = quoted_text_argument(input)?;
    Ok(filter_result_lines(&query, text, mode))
}

pub(super) fn search_result_text(
    arguments: &str,
    text: &str,
    mode: TextWordMatch,
) -> Result<String, TextError> {
    let query = result_search_words(arguments)?;
    Ok(filter_result_lines(&query, text, mode))
}

pub(super) fn search_result_text_csv(
    arguments: &str,
    text: &str,
    mode: TextWordMatch,
) -> Result<String, TextError> {
    let query = result_search_words(arguments)?;
    filter_result_lines_csv(&query, text, mode)
}

fn result_search_words(arguments: &str) -> Result<String, TextError> {
    let (query, rest) = text_operand(arguments)?;
    if !rest.trim().is_empty() {
        return Err(TextError::InvalidTextArgument);
    }
    if query.contains('\0') {
        return Err(TextError::NullCharacter);
    }
    Ok(query)
}

pub(super) fn search_result_regex_lines(
    arguments: &str,
    text: &str,
    table: bool,
) -> Result<String, TextError> {
    let pattern = compile_regex(&result_search_words(arguments)?)?;
    let format = if table {
        LineOutput::Csv
    } else {
        LineOutput::Text
    };
    filter_compiled_regex_lines(&pattern, text, true, format)
}

pub(super) fn first_result_regex_byte(arguments: &str, line: &str) -> Option<usize> {
    let (pattern, _) = text_operand(arguments).ok()?;
    compile_regex(&pattern)
        .ok()?
        .find(line)
        .map(|found| found.start())
}

pub(super) fn first_result_keyword_byte(arguments: &str, line: &str) -> Option<usize> {
    let (query, _) = text_operand(arguments).ok()?;
    let key = search_key(line);
    let start = search_key(&query)
        .split_whitespace()
        .filter_map(|word| key.find(word))
        .min()?;

    // 全角转换和小写展开会改变字节数，定位时使用原文的字符边界。
    let mut normalized_end = 0;
    for (offset, ch) in line.char_indices() {
        let narrowed = match ch {
            '\u{3000}' => ' ',
            _ => narrow_ascii_graphic(ch),
        };
        normalized_end += narrowed.to_lowercase().map(char::len_utf8).sum::<usize>();
        if start < normalized_end {
            return Some(offset);
        }
    }
    None
}

fn filter_result_lines(query: &str, text: &str, mode: TextWordMatch) -> String {
    let query = search_key(query);
    let words: Vec<_> = query.split_whitespace().collect();
    if words.is_empty() {
        return text.to_owned();
    }
    logical_newline_pattern()
        .split(text)
        .filter(|line| mode.matches(line, &words))
        .collect::<Vec<_>>()
        .join("\n")
}

fn search_text_lines_csv(input: &str, mode: TextWordMatch) -> Result<String, TextError> {
    let (query, text) = quoted_text_argument(input)?;
    filter_result_lines_csv(&query, text, mode)
}

fn line_keyword_summary_csv(input: &str) -> Result<String, TextError> {
    let (query, text) = quoted_text_argument(input)?;
    let query = search_key(&query);
    let words: Vec<_> = query.split_whitespace().collect();
    if words.is_empty() {
        return Err(TextError::EmptySearchText);
    }
    let mut total = 0;
    let mut all = 0;
    let mut any = 0;
    for (_, line) in numbered_text_lines(text, logical_newline_pattern()) {
        let key = search_key(line);
        let hits = words.iter().filter(|word| key.contains(**word)).count();
        total += 1;
        all += usize::from(hits == words.len());
        any += usize::from(hits > 0);
    }
    let none = total - any;
    Ok(format!(
        "条件,行数\r\n全部行,{total}\r\n匹配全部词,{all}\r\n匹配任一词,{any}\r\n无关键词,{none}"
    ))
}

fn filter_result_lines_csv(
    query: &str,
    text: &str,
    mode: TextWordMatch,
) -> Result<String, TextError> {
    let query = search_key(query);
    let words: Vec<_> = query.split_whitespace().collect();
    numbered_line_report(text, |line| mode.matches(line, &words))
}

fn numbered_line_report(text: &str, matches: impl Fn(&str) -> bool) -> Result<String, TextError> {
    line_position_report(
        numbered_text_lines(text, logical_newline_pattern()).filter(|(_, line)| matches(line)),
    )
}

fn line_position_report<'a>(
    lines: impl Iterator<Item = (usize, &'a str)>,
) -> Result<String, TextError> {
    let mut csv = String::from("原行号,原文");
    for (index, line) in lines {
        let number = (index + 1).to_string();
        append_bounded_csv_row(
            &mut csv,
            [number.as_str(), line].into_iter(),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(csv)
}

fn filter_lines(input: &str, keep_matches: bool) -> Result<String, TextError> {
    let (needle, text) = quoted_text_argument(input)?;
    if needle.is_empty() {
        return Err(TextError::EmptySearchText);
    }
    Ok(select_lines(text, |line| {
        line.contains(needle.as_str()) == keep_matches
    }))
}

fn filter_regex_lines(
    input: &str,
    keep_matches: bool,
    format: LineOutput,
) -> Result<String, TextError> {
    let (pattern, text) = regex_text_argument(input)?;
    filter_compiled_regex_lines(&pattern, text, keep_matches, format)
}

fn filter_compiled_regex_lines(
    pattern: &Regex,
    text: &str,
    keep_matches: bool,
    format: LineOutput,
) -> Result<String, TextError> {
    let matches = |line: &str| pattern.is_match(line) == keep_matches;
    match format {
        LineOutput::Text => Ok(numbered_text_lines(text, logical_newline_pattern())
            .filter_map(|(_, line)| matches(line).then_some(line))
            .collect::<Vec<_>>()
            .join("\n")),
        LineOutput::Csv => numbered_line_report(text, matches),
    }
}

enum LineOutput {
    Text,
    Csv,
}

fn match_line_context(
    input: &str,
    use_regex: bool,
    format: LineOutput,
) -> Result<String, TextError> {
    let ((pattern, before, after), text) = json_argument_and_tail::<(String, usize, usize)>(input)
        .ok_or(TextError::LineContextArguments)?;
    if pattern.is_empty() {
        return Err(TextError::EmptySearchText);
    }
    if pattern.contains('\0') {
        return Err(TextError::NullCharacter);
    }
    if text.is_empty() {
        return Err(TextError::MissingText);
    }
    if use_regex {
        let regex = compile_regex(&pattern)?;
        lines_around_matches(text, before, after, format, |line| regex.is_match(line))
    } else {
        lines_around_matches(text, before, after, format, |line| line.contains(&pattern))
    }
}

fn lines_around_matches(
    text: &str,
    before: usize,
    after: usize,
    format: LineOutput,
    matches: impl Fn(&str) -> bool,
) -> Result<String, TextError> {
    // 两个迭代器都只向前扫描，重叠的上下文只输出一次。
    let mut remaining = text.lines().enumerate().peekable();
    let mut output = match format {
        LineOutput::Text => String::new(),
        LineOutput::Csv => "行号,命中,原文".to_owned(),
    };
    let mut wrote_line = false;
    for (index, line) in text.lines().enumerate() {
        if !matches(line) {
            continue;
        }
        let start = index.saturating_sub(before);
        let end = index.saturating_add(after);
        while let Some((row, line)) = remaining.next_if(|&(row, _)| row <= end) {
            if row >= start {
                match format {
                    LineOutput::Text => {
                        if wrote_line {
                            output.push('\n');
                        }
                        output.push_str(line);
                        wrote_line = true;
                    }
                    LineOutput::Csv => {
                        let row_number = (row + 1).to_string();
                        let hit = if matches(line) { "1" } else { "0" };
                        append_bounded_csv_row(
                            &mut output,
                            [row_number.as_str(), hit, line].into_iter(),
                            TextError::ResultTooLarge,
                        )?;
                    }
                }
            }
        }
    }
    Ok(output)
}

fn select_text_column(input: &str) -> Result<String, TextError> {
    let (delimiter, input) = quoted_text_argument(input)?;
    if delimiter.is_empty() {
        return Err(TextError::EmptyDelimiter);
    }
    let (column, text) = input
        .split_once(char::is_whitespace)
        .ok_or(TextError::IncompleteTextArgument)?;
    let column = column
        .parse::<usize>()
        .ok()
        .and_then(|value| value.checked_sub(1))
        .ok_or(TextError::InvalidColumn)?;
    let values = text_payload(text)?
        .lines()
        .map(|line| {
            line.split(&delimiter)
                .nth(column)
                .ok_or(TextError::MissingColumn)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(values.join("\n"))
}

fn take_edge_lines(input: &str, from_end: bool) -> Result<String, TextError> {
    let (count, text) = input
        .trim_start()
        .split_once(char::is_whitespace)
        .ok_or(TextError::EdgeLineCount)?;
    let count = count
        .parse::<usize>()
        .ok()
        .filter(|&count| count > 0)
        .ok_or(TextError::EdgeLineCount)?;
    let text = text_payload(text)?;
    let lines = text.lines();
    let mut selected: Vec<_> = if from_end {
        lines.rev().take(count).collect()
    } else {
        lines.take(count).collect()
    };
    if from_end {
        selected.reverse();
    }
    Ok(selected.join("\n"))
}

fn take_spaced_lines(input: &str) -> Result<String, TextError> {
    let (arguments, text) = input
        .split_once(char::is_whitespace)
        .ok_or(TextError::InvalidLineStep)?;
    let (start, step) = arguments
        .split_once([',', '，'])
        .ok_or(TextError::InvalidLineStep)?;
    let start = start
        .parse::<usize>()
        .ok()
        .and_then(|row| row.checked_sub(1))
        .ok_or(TextError::InvalidLineStep)?;
    let step = step
        .parse::<usize>()
        .ok()
        .filter(|&step| step > 0)
        .ok_or(TextError::InvalidLineStep)?;
    let text = text_payload(text)?;
    let mut lines = text.lines().skip(start).step_by(step);
    let first = lines.next().ok_or(TextError::MissingLine)?;
    Ok(std::iter::once(first)
        .chain(lines)
        .collect::<Vec<_>>()
        .join("\n"))
}

fn select_text_line_ranges(input: &str, keep_selected: bool) -> Result<String, TextError> {
    let (ranges, text) = input
        .split_once(char::is_whitespace)
        .ok_or(TextError::IncompleteTextArgument)?;
    let text = text_payload(text)?;
    select_text_lines(ranges, text.lines().collect(), keep_selected)
}

fn select_text_line_ranges_csv(input: &str) -> Result<String, TextError> {
    let (ranges, text) = input
        .split_once(char::is_whitespace)
        .ok_or(TextError::IncompleteTextArgument)?;
    pick_original_result_line_report(ranges, text_payload(text)?)
}

pub(super) fn pick_original_result_line_report(
    ranges: &str,
    text: &str,
) -> Result<String, TextError> {
    let lines: Vec<_> = logical_newline_pattern().split(text).collect();
    let selected = selected_line_indices(ranges.trim(), lines.len())?;
    line_position_report(
        lines
            .into_iter()
            .zip(selected)
            .enumerate()
            .filter_map(|(index, (line, selected))| selected.then_some((index, line))),
    )
}

pub(super) fn pick_original_result_lines(ranges: &str, text: &str) -> Result<String, TextError> {
    let lines = logical_newline_pattern().split(text).collect();
    select_text_lines(ranges.trim(), lines, true)
}

fn select_text_lines(
    ranges: &str,
    lines: Vec<&str>,
    keep_selected: bool,
) -> Result<String, TextError> {
    let selected = selected_line_indices(ranges, lines.len())?;
    Ok(lines
        .into_iter()
        .zip(selected)
        .filter_map(|(line, selected)| (selected == keep_selected).then_some(line))
        .collect::<Vec<_>>()
        .join("\n"))
}

fn selected_line_indices(ranges: &str, line_count: usize) -> Result<Vec<bool>, TextError> {
    select_index_ranges(ranges, line_count).map_err(|error| match error {
        IndexRangeError::Invalid => TextError::InvalidLineRange,
        IndexRangeError::OutOfBounds => TextError::MissingLine,
    })
}

fn regex_text_argument(input: &str) -> Result<(Regex, &str), TextError> {
    let (pattern, text) = quoted_text_argument(input)?;
    Ok((compile_regex(&pattern)?, text))
}

fn regex_line_counts_csv(input: &str) -> Result<String, TextError> {
    const MAX_INPUT_BYTES: usize = 16 * 1024;
    let (pattern, text) = regex_text_argument(input)?;
    if text.len() > MAX_INPUT_BYTES {
        return Err(TextError::RegexLineCountInputTooLarge);
    }
    let mut csv = String::from("原行号,匹配次数,原文");
    for (index, line) in numbered_text_lines(text, logical_newline_pattern()) {
        let number = (index + 1).to_string();
        let matches = pattern.find_iter(line).count().to_string();
        append_bounded_csv_row(
            &mut csv,
            [number.as_str(), matches.as_str(), line].into_iter(),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(csv)
}

fn extract_regex_group(input: &str) -> Result<String, TextError> {
    let (pattern, index, text) = regex_group_arguments(input)?;
    Ok(regex_group_matches(&pattern, index, text)
        .collect::<Vec<_>>()
        .join("\n"))
}

fn regex_group_frequency_csv(input: &str) -> Result<String, TextError> {
    let (pattern, index, text) = regex_group_arguments(input)?;
    if text.len() > MAX_REGEX_FREQUENCY_INPUT_BYTES {
        return Err(TextError::RegexFrequencyInputTooLarge);
    }
    let result = frequency_csv("捕获值", regex_group_matches(&pattern, index, text));
    if result.contains('\0') {
        return Err(TextError::NullCharacter);
    }
    Ok(result)
}

fn regex_group_arguments(input: &str) -> Result<(Regex, usize, &str), TextError> {
    let (group, input) = input
        .trim_start()
        .split_once(char::is_whitespace)
        .ok_or(TextError::IncompleteRegexGroup)?;
    let (pattern, text) = regex_text_argument(input).map_err(|error| match error {
        TextError::IncompleteTextArgument => TextError::IncompleteRegexGroup,
        _ => error,
    })?;
    let index = regex_group_index(&pattern, group)?;
    Ok((pattern, index, text))
}

fn regex_group_matches<'a>(
    pattern: &'a Regex,
    index: usize,
    text: &'a str,
) -> impl Iterator<Item = &'a str> {
    pattern
        .captures_iter(text)
        .filter_map(move |captures| captures.get(index))
        .filter(|matched| !matched.is_empty())
        .map(|matched| matched.as_str())
}

pub(super) fn regex_group_index(pattern: &Regex, group: &str) -> Result<usize, TextError> {
    group
        .parse::<usize>()
        .ok()
        .filter(|&index| index < pattern.captures_len())
        .or_else(|| pattern.capture_names().position(|name| name == Some(group)))
        .ok_or(TextError::UnknownRegexGroup)
}

struct MatchPosition<'text> {
    text: &'text str,
    newlines: Peekable<Matches<'static, 'text>>,
    last_start: usize,
    line: usize,
    column: usize,
}

impl<'text> MatchPosition<'text> {
    fn new(text: &'text str) -> Self {
        Self {
            text,
            newlines: logical_newline_pattern().find_iter(text).peekable(),
            last_start: 0,
            line: 1,
            column: 1,
        }
    }

    fn advance(&mut self, start: usize) {
        while let Some(newline) = self.newlines.next_if(|newline| newline.end() <= start) {
            self.line += 1;
            self.column = 1;
            self.last_start = newline.end();
        }
        self.column += self.text[self.last_start..start].chars().count();
        self.last_start = start;
    }
}

fn regex_captures_to_csv(input: &str, include_position: bool) -> Result<String, TextError> {
    let (pattern, text) = regex_text_argument(input)?;
    if pattern.captures_len() <= 1 {
        return Err(TextError::MissingRegexCaptures);
    }
    let capture_headers = pattern
        .capture_names()
        .enumerate()
        .skip(1)
        .map(|(index, name)| match name {
            Some(name @ ("原文行号" | "原文列号")) if include_position => {
                format!("{name}（捕获组）")
            }
            Some(name) => name.to_owned(),
            None => index.to_string(),
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut result = if include_position {
        String::from("原文行号,原文列号,")
    } else {
        String::new()
    };
    result.push_str(&capture_headers);
    let mut position = MatchPosition::new(text);
    for captures in pattern.captures_iter(text) {
        result.push_str("\r\n");
        if include_position {
            let start = captures.get(0).expect("组 0 包含整项匹配").start();
            position.advance(start);
            write!(result, "{},{},", position.line, position.column).expect("写入 String 不会出错");
        }
        for (column, matched) in captures.iter().skip(1).enumerate() {
            if column > 0 {
                result.push(',');
            }
            let value = matched.map_or("", |matched| matched.as_str());
            if value.contains('\0') {
                return Err(TextError::NullCharacter);
            }
            result.push_str(&csv_cell(value));
        }
        if result.len() > MAX_EXPANDED_TEXT_BYTES {
            return Err(TextError::ResultTooLarge);
        }
    }
    Ok(result)
}

pub(super) fn compile_regex(pattern: &str) -> Result<Regex, TextError> {
    if pattern.is_empty() {
        return Err(TextError::EmptySearchText);
    }
    RegexBuilder::new(pattern)
        .size_limit(256 * 1024)
        .dfa_size_limit(256 * 1024)
        .build()
        .map_err(|_| TextError::InvalidRegex)
}

fn select_lines(text: &str, matches: impl Fn(&str) -> bool) -> String {
    text.lines()
        .filter(|line| matches(line))
        .collect::<Vec<_>>()
        .join("\n")
}

fn read_text_pair(input: &str) -> Result<(String, String), TextError> {
    let read_lists = || {
        let (first, rest) = replacement_argument(input)?;
        let (second, rest) = replacement_argument(rest)?;
        if !rest.trim().is_empty() {
            return Err(TextError::InvalidReplacementArguments);
        }
        Ok((first, second))
    };
    let (first, second) = read_lists().map_err(|error| match error {
        TextError::IncompleteReplacement => TextError::IncompleteLineComparison,
        TextError::InvalidReplacementArguments => TextError::InvalidLineComparison,
        _ => error,
    })?;
    if first.contains('\0') || second.contains('\0') {
        return Err(TextError::NullCharacter);
    }
    Ok((first, second))
}

fn pair_lines_as_csv(input: &str) -> Result<String, TextError> {
    let texts = if input.trim_start().starts_with('[') {
        let texts =
            serde_json::from_str::<Vec<String>>(input).map_err(|_| TextError::CsvTextColumns)?;
        if !(2..=128).contains(&texts.len()) {
            return Err(TextError::CsvTextColumns);
        }
        if texts.iter().any(|text| text.contains('\0')) {
            return Err(TextError::NullCharacter);
        }
        texts
    } else {
        let (left, right) = read_text_pair(input)?;
        vec![left, right]
    };
    let mut columns = texts
        .iter()
        .map(|text| text.lines().peekable())
        .collect::<Vec<_>>();
    let mut output = String::new();
    while columns.iter_mut().any(|lines| lines.peek().is_some()) {
        append_bounded_csv_row(
            &mut output,
            columns
                .iter_mut()
                .map(|lines| lines.next().unwrap_or_default()),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(output)
}

fn chunk_lines_as_csv(input: &str) -> Result<String, TextError> {
    let (columns, text) = input
        .trim_start()
        .split_once(char::is_whitespace)
        .ok_or(TextError::CsvColumnCount)?;
    let columns = columns
        .parse::<usize>()
        .ok()
        .filter(|columns| (1..=128).contains(columns))
        .ok_or(TextError::CsvColumnCount)?;
    let mut lines = text_payload(text)?.lines().peekable();
    let mut output = String::new();
    while lines.peek().is_some() {
        let fields = lines
            .by_ref()
            .take(columns)
            .chain(std::iter::repeat(""))
            .take(columns);
        append_bounded_csv_row(&mut output, fields, TextError::ResultTooLarge)?;
    }
    Ok(output)
}

fn fixed_width_csv(input: &str) -> Result<String, TextError> {
    let invalid = TextError::FixedWidthColumns;
    let (widths, text) = json_argument_and_tail::<Vec<usize>>(input).ok_or(invalid)?;
    if !(1..=32).contains(&widths.len()) || widths.iter().any(|width| !(1..=4096).contains(width)) {
        return Err(invalid);
    }
    if text.is_empty() {
        return Err(TextError::MissingText);
    }
    if text.contains('\0') {
        return Err(TextError::NullCharacter);
    }

    let mut csv = String::new();
    let headings: Vec<_> = (1..=widths.len())
        .map(|column| format!("列{column}"))
        .collect();
    let limit = TextError::ResultTooLarge;
    append_bounded_csv_row(
        &mut csv,
        headings.iter().map(String::as_str).chain(["余下"]),
        limit,
    )?;
    for line in text.lines() {
        let mut graphemes = line.grapheme_indices(true);
        let mut start = 0;
        let mut fields = Vec::with_capacity(widths.len() + 1);
        for &width in &widths {
            let end = graphemes
                .nth(width - 1)
                .map_or(line.len(), |(offset, grapheme)| offset + grapheme.len());
            fields.push(&line[start..end]);
            start = end;
        }
        fields.push(&line[start..]);
        append_bounded_csv_row(&mut csv, fields.into_iter(), limit)?;
    }
    Ok(csv)
}

enum LineSetOperation {
    Intersection,
    FirstOnly,
    Union,
    SymmetricDifference,
}

fn compare_line_sets(input: &str, operation: LineSetOperation) -> Result<String, TextError> {
    let (first, second) = read_text_pair(input)?;
    if matches!(operation, LineSetOperation::Union) {
        return Ok(join_distinct_lines(first.lines().chain(second.lines())));
    }
    let second_values: HashSet<_> = second.lines().collect();
    let keep_common = matches!(operation, LineSetOperation::Intersection);
    let selected_first_lines = first
        .lines()
        .filter(|&line| second_values.contains(line) == keep_common);
    if matches!(operation, LineSetOperation::SymmetricDifference) {
        let first_values: HashSet<_> = first.lines().collect();
        let selected_second_lines = second.lines().filter(|&line| !first_values.contains(line));
        return Ok(join_distinct_lines(
            selected_first_lines.chain(selected_second_lines),
        ));
    }
    Ok(join_distinct_lines(selected_first_lines))
}

fn join_distinct_lines<'a>(lines: impl Iterator<Item = &'a str>) -> String {
    distinct_lines(lines).collect::<Vec<_>>().join("\n")
}

fn distinct_lines<'a>(lines: impl Iterator<Item = &'a str>) -> impl Iterator<Item = &'a str> {
    let mut seen = HashSet::new();
    lines.filter(move |&line| seen.insert(line))
}

fn edit_distance(input: &str) -> Result<String, TextError> {
    let (first, second) = read_text_pair(input)?;
    let mut remaining_work = MAX_TEXT_COMPARISON_WORK;
    Ok(grapheme_edit_distance(&first, &second, &mut remaining_work)?.to_string())
}

fn common_substring(input: &str) -> Result<String, TextError> {
    let (first, second) = read_text_pair(input)?;
    let mut remaining_work = MAX_TEXT_COMPARISON_WORK;
    grapheme_common_substring(&first, &second, &mut remaining_work).map(str::to_owned)
}

pub(super) fn grapheme_common_substring<'a>(
    first: &'a str,
    second: &str,
    remaining_work: &mut usize,
) -> Result<&'a str, TextError> {
    let first_graphemes: Vec<_> = first
        .grapheme_indices(true)
        .take(MAX_COMPARISON_GRAPHEMES + 1)
        .collect();
    let second_graphemes: Vec<_> = second
        .graphemes(true)
        .take(MAX_COMPARISON_GRAPHEMES + 1)
        .collect();
    if first_graphemes.len().max(second_graphemes.len()) > MAX_COMPARISON_GRAPHEMES {
        return Err(TextError::TooManyCommonSubstringGraphemes);
    }
    let work = (first_graphemes.len() + 1) * (second_graphemes.len() + 1);
    *remaining_work = remaining_work
        .checked_sub(work)
        .ok_or(TextError::CommonSubstringWorkLimit)?;

    let mut suffix_lengths = vec![0; second_graphemes.len() + 1];
    let mut best_length = 0;
    let mut best_end = 0;
    for (left, &(_, left_grapheme)) in first_graphemes.iter().enumerate() {
        // 从右往左更新，保留上一行的左上角长度。
        for (right, &right_grapheme) in second_graphemes.iter().enumerate().rev() {
            let length = if left_grapheme == right_grapheme {
                suffix_lengths[right] + 1
            } else {
                0
            };
            suffix_lengths[right + 1] = length;
            if length > best_length {
                best_length = length;
                best_end = left + 1;
            }
        }
    }

    let byte_offset = |index| {
        first_graphemes
            .get(index)
            .map_or(first.len(), |&(start, _)| start)
    };
    Ok(&first[byte_offset(best_end - best_length)..byte_offset(best_end)])
}

pub(super) fn grapheme_edit_distance(
    first: &str,
    second: &str,
    remaining_work: &mut usize,
) -> Result<usize, TextError> {
    let first: Vec<_> = first
        .graphemes(true)
        .take(MAX_COMPARISON_GRAPHEMES + 1)
        .collect();
    let second: Vec<_> = second
        .graphemes(true)
        .take(MAX_COMPARISON_GRAPHEMES + 1)
        .collect();
    if first.len().max(second.len()) > MAX_COMPARISON_GRAPHEMES {
        return Err(TextError::TooManyEditGraphemes);
    }
    let work = (first.len() + 1) * (second.len() + 1);
    *remaining_work = remaining_work
        .checked_sub(work)
        .ok_or(TextError::EditDistanceWorkLimit)?;

    let mut distances: Vec<_> = (0..=second.len()).collect();
    for (row, grapheme) in first.iter().enumerate() {
        let mut diagonal = distances[0];
        distances[0] = row + 1;
        for (column, other) in second.iter().enumerate() {
            let above = distances[column + 1];
            let remove = above + 1;
            let insert = distances[column] + 1;
            let replace = diagonal + usize::from(grapheme != other);
            distances[column + 1] = remove.min(insert).min(replace);
            diagonal = above;
        }
    }
    Ok(distances[second.len()])
}

#[derive(PartialEq, Eq)]
enum LineChange {
    Unchanged,
    Removed,
    Added,
}

struct LineDiffRow<'a> {
    change: LineChange,
    line: &'a str,
    left: usize,
    right: usize,
}

pub(super) fn text_diff_line_source_range(
    term: &str,
    line: usize,
    expected: &str,
    right: bool,
) -> Option<Range<usize>> {
    let (operation, operands) = term.split_once(char::is_whitespace)?;
    let pair = match operation.to_ascii_lowercase().as_str() {
        "逐行比较csv" | "diff-lines-csv" => operands,
        "差异上下文csv" | "diff-context-csv" => {
            json_argument_and_tail::<(usize, usize)>(operands)?.1
        }
        _ => return None,
    };
    let start = line.checked_sub(1)?;
    text_diff_operand_range(term, pair, start..line, Some(expected), right)
}

pub(super) fn text_diff_block_source_range(
    term: &str,
    line: usize,
    count: usize,
    right: bool,
) -> Option<Range<usize>> {
    let (operation, pair) = term.split_once(char::is_whitespace)?;
    if !operation.eq_ignore_ascii_case("差异块CSV")
        && !operation.eq_ignore_ascii_case("diff-blocks-csv")
    {
        return None;
    }
    let start = line.checked_sub(1)?;
    text_diff_operand_range(term, pair, start..start.checked_add(count)?, None, right)
}

fn text_diff_operand_range(
    term: &str,
    pair: &str,
    lines: Range<usize>,
    expected: Option<&str>,
    right: bool,
) -> Option<Range<usize>> {
    if lines.is_empty() {
        return None;
    }
    let first = pair.trim_start();
    let (before, middle) = replacement_argument(first).ok()?;
    let second = middle.trim_start();
    let (after, tail) = replacement_argument(second).ok()?;
    if !tail.trim().is_empty() {
        return None;
    }
    let (decoded, quoted) = if right {
        (after, second.strip_suffix(tail)?)
    } else {
        (before, first.strip_suffix(middle)?)
    };
    let mut source_lines = decoded.lines().skip(lines.start).take(lines.len());
    let first = source_lines.next()?;
    if expected.is_some_and(|expected| first != expected) {
        return None;
    }
    let last = if lines.len() == 1 {
        first
    } else {
        source_lines.nth(lines.len() - 2)?
    };
    let decoded_start = first.as_ptr().addr() - decoded.as_ptr().addr();
    let decoded_end = last.as_ptr().addr() - decoded.as_ptr().addr() + last.len();
    let literal = quoted
        .strip_prefix('“')
        .and_then(|quoted| quoted.strip_suffix('”'));
    let (body, start, end) = if let Some(body) = literal {
        (body, decoded_start, decoded_end)
    } else {
        let body = quoted.strip_prefix('"')?.strip_suffix('"')?;
        (
            body,
            encoded_json_string_offset(body, &decoded[..decoded_start])?,
            encoded_json_string_offset(body, &decoded[..decoded_end])?,
        )
    };
    let base = body.as_ptr().addr() - term.as_ptr().addr();
    Some(base + start..base + end)
}

fn encoded_json_string_offset(encoded: &str, decoded_prefix: &str) -> Option<usize> {
    let mut offset = 0;
    for scalar in decoded_prefix.chars() {
        let remainder = encoded.get(offset..)?;
        offset += if remainder.starts_with("\\u") {
            // 补充平面码位在 JSON 转义中占两个相邻的 UTF-16 码元。
            6 * scalar.len_utf16()
        } else if remainder.starts_with('\\') {
            2
        } else {
            scalar.len_utf8()
        };
    }
    (offset <= encoded.len()).then_some(offset)
}

fn diff_context_csv(input: &str) -> Result<String, TextError> {
    let (context, pair) =
        json_argument_and_tail::<(usize, usize)>(input).ok_or(TextError::DiffContextArguments)?;
    diff_lines(pair, LineOutput::Csv, Some(context))
}

fn first_difference_csv(input: &str) -> Result<String, TextError> {
    let (before, after) = read_text_pair(input)?;
    let left = before.chars().map(Some).chain([None]);
    let right = after.chars().map(Some).chain([None]);
    let mut result = String::from("码位位置,字节位置,原码位,原字符,新码位,新字符");
    let mut offset = 1;
    for (index, (old, new)) in left.zip(right).enumerate() {
        if old == new {
            offset += old.map_or(0, char::len_utf8);
            continue;
        }
        let describe = |value: Option<char>| match value {
            Some(character) => [
                format!("U+{:04X}", u32::from(character)),
                report_character(character),
            ],
            None => [String::new(), "末尾".to_owned()],
        };
        let [old_code, old_character] = describe(old);
        let [new_code, new_character] = describe(new);
        let fields = [
            (index + 1).to_string(),
            offset.to_string(),
            old_code,
            old_character,
            new_code,
            new_character,
        ];
        append_bounded_csv_row(
            &mut result,
            fields.iter().map(String::as_str),
            TextError::ResultTooLarge,
        )?;
        break;
    }
    Ok(result)
}

fn diff_blocks_csv(input: &str) -> Result<String, TextError> {
    let (before, after) = read_text_pair(input)?;
    let changes = diff_line_changes(&before, &after)?;
    let mut result = String::from("原起行,删除行数,新起行,新增行数");
    for block in changes.chunk_by(|left, right| {
        (left.change == LineChange::Unchanged) == (right.change == LineChange::Unchanged)
    }) {
        let first = &block[0];
        if first.change == LineChange::Unchanged {
            continue;
        }
        let removed = block
            .iter()
            .filter(|row| row.change == LineChange::Removed)
            .count();
        let original = first.left + usize::from(first.change == LineChange::Added);
        let modified = first.right + usize::from(first.change == LineChange::Removed);
        let fields =
            [original, removed, modified, block.len() - removed].map(|value| value.to_string());
        append_bounded_csv_row(
            &mut result,
            fields.iter().map(String::as_str),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(result)
}

fn diff_line_changes<'a>(
    before: &'a str,
    after: &'a str,
) -> Result<Vec<LineDiffRow<'a>>, TextError> {
    let before: Vec<_> = before.lines().take(MAX_DIFF_LINES + 1).collect();
    let after: Vec<_> = after.lines().take(MAX_DIFF_LINES + 1).collect();
    if before.len() > MAX_DIFF_LINES || after.len() > MAX_DIFF_LINES {
        return Err(TextError::TooManyDiffLines);
    }
    if before == after {
        return Ok(before
            .into_iter()
            .enumerate()
            .map(|(index, line)| LineDiffRow {
                change: LineChange::Unchanged,
                line,
                left: index + 1,
                right: index + 1,
            })
            .collect());
    }
    let columns = after.len() + 1;
    let index = |left, right| left * columns + right;
    let mut common = vec![0_u16; (before.len() + 1) * columns];
    // 记录两组后缀的最长公共子序列长度，从首行回溯增删。
    for (left, before_line) in before.iter().enumerate().rev() {
        for (right, after_line) in after.iter().enumerate().rev() {
            common[index(left, right)] = if before_line == after_line {
                common[index(left + 1, right + 1)] + 1
            } else {
                common[index(left + 1, right)].max(common[index(left, right + 1)])
            };
        }
    }
    let mut changes = Vec::with_capacity(before.len() + after.len());
    let (mut left, mut right) = (0, 0);
    while left < before.len() || right < after.len() {
        let (change, line) =
            if left < before.len() && right < after.len() && before[left] == after[right] {
                let line = before[left];
                left += 1;
                right += 1;
                (LineChange::Unchanged, line)
            } else if right == after.len()
                || (left < before.len()
                    && common[index(left + 1, right)] >= common[index(left, right + 1)])
            {
                let line = before[left];
                left += 1;
                (LineChange::Removed, line)
            } else {
                let line = after[right];
                right += 1;
                (LineChange::Added, line)
            };
        changes.push(LineDiffRow {
            change,
            line,
            left,
            right,
        });
    }
    Ok(changes)
}

fn diff_lines(
    input: &str,
    output: LineOutput,
    context: Option<(usize, usize)>,
) -> Result<String, TextError> {
    let (before, after) = read_text_pair(input)?;
    let changes = diff_line_changes(&before, &after)?;
    if matches!(output, LineOutput::Text)
        && changes
            .iter()
            .all(|row| row.change == LineChange::Unchanged)
    {
        return Ok("两组文本各行相同".to_owned());
    }
    let included = context.map(|(preceding, following)| {
        let mut included = vec![false; changes.len()];
        let mut through = 0;
        for (index, row) in changes.iter().enumerate() {
            if row.change == LineChange::Unchanged {
                continue;
            }
            let start = index.saturating_sub(preceding).max(through);
            let end = index
                .saturating_add(following)
                .saturating_add(1)
                .min(changes.len());
            included[start..end].fill(true);
            through = end;
        }
        included
    });
    let mut result = match output {
        LineOutput::Text => String::new(),
        LineOutput::Csv => "操作,原行号,新行号,内容".to_owned(),
    };
    for (
        index,
        LineDiffRow {
            change,
            line,
            left,
            right,
        },
    ) in changes.into_iter().enumerate()
    {
        if included.as_ref().is_some_and(|shown| !shown[index]) {
            continue;
        }
        match output {
            LineOutput::Text => {
                let prefix = match change {
                    LineChange::Unchanged => "  ",
                    LineChange::Removed => "- ",
                    LineChange::Added => "+ ",
                };
                if result.len() + prefix.len() + line.len() + 1 > MAX_EXPANDED_TEXT_BYTES {
                    return Err(TextError::ResultTooLarge);
                }
                writeln!(result, "{prefix}{line}").expect("写入 String 不会出错");
            }
            LineOutput::Csv => {
                let (label, original, modified) = match change {
                    LineChange::Unchanged => ("相同", left.to_string(), right.to_string()),
                    LineChange::Removed => ("删除", left.to_string(), String::new()),
                    LineChange::Added => ("新增", String::new(), right.to_string()),
                };
                append_bounded_csv_row(
                    &mut result,
                    [label, original.as_str(), modified.as_str(), line].into_iter(),
                    TextError::ResultTooLarge,
                )?;
            }
        }
    }
    if matches!(output, LineOutput::Text) {
        result.pop();
    }
    Ok(result)
}

fn replacement_parts(input: &str) -> Result<(String, String, &str), TextError> {
    let (needle, rest) = replacement_argument(input)?;
    let (replacement, rest) = replacement_argument(rest)?;
    let text = text_payload(rest).map_err(|error| match error {
        TextError::MissingText => TextError::IncompleteReplacement,
        _ => error,
    })?;
    Ok((needle, replacement, text))
}

fn replace_text(input: &str) -> Result<String, TextError> {
    let (needle, replacement, text) = replacement_parts(input)?;
    Ok(replace_literal_matches(text, &needle, &replacement)?.into_owned())
}

pub(super) fn replace_literal_matches<'a>(
    text: &'a str,
    needle: &str,
    replacement: &str,
) -> Result<Cow<'a, str>, TextError> {
    if needle.is_empty() {
        return Err(TextError::EmptySearchText);
    }
    let matches = text.matches(needle).count();
    let kept_bytes = text.len() - matches * needle.len();
    let result_bytes = kept_bytes.saturating_add(matches.saturating_mul(replacement.len()));
    if result_bytes > MAX_EXPANDED_TEXT_BYTES {
        return Err(TextError::ResultTooLarge);
    }
    if matches != 0 && replacement.contains('\0') {
        return Err(TextError::NullCharacter);
    }
    Ok(if matches == 0 {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.replace(needle, replacement))
    })
}

fn replace_regex(input: &str) -> Result<String, TextError> {
    let (pattern, replacement, text) = replacement_parts(input)?;
    let pattern = compile_regex(&pattern)?;
    replace_regex_matches(text, &pattern, &replacement)
}

fn regex_replacement_csv(input: &str) -> Result<String, TextError> {
    let (pattern, replacement, text) = replacement_parts(input)?;
    let pattern = compile_regex(&pattern)?;
    let mut position = MatchPosition::new(text);
    let mut result = String::from("原文行号,原文列号,匹配,替换");
    let mut expanded = String::new();
    for captures in pattern.captures_iter(text) {
        let matched = captures.get_match();
        position.advance(matched.start());
        expanded.clear();
        captures.expand(&replacement, &mut expanded);
        if matched.as_str().contains('\0') || expanded.contains('\0') {
            return Err(TextError::NullCharacter);
        }
        let row = position.line.to_string();
        let column = position.column.to_string();
        append_bounded_csv_row(
            &mut result,
            [
                row.as_str(),
                column.as_str(),
                matched.as_str(),
                expanded.as_str(),
            ]
            .into_iter(),
            TextError::ResultTooLarge,
        )?;
    }
    Ok(result)
}

pub(super) fn replace_regex_matches(
    text: &str,
    pattern: &Regex,
    replacement: &str,
) -> Result<String, TextError> {
    let mut result = String::with_capacity(text.len());
    let mut last_end = 0;
    for captures in pattern.captures_iter(text) {
        let matched = captures.get_match();
        result.push_str(&text[last_end..matched.start()]);
        captures.expand(replacement, &mut result);
        if result.len() > MAX_EXPANDED_TEXT_BYTES {
            return Err(TextError::ResultTooLarge);
        }
        last_end = matched.end();
    }
    if result.len().saturating_add(text.len() - last_end) > MAX_EXPANDED_TEXT_BYTES {
        return Err(TextError::ResultTooLarge);
    }
    result.push_str(&text[last_end..]);
    if result.contains('\0') {
        return Err(TextError::NullCharacter);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_only_complete_ansi_style_sequences() {
        for (query, expected) in [
            (
                "去ANSI样式 \x1b[31m错误\x1b[0m \u{009B}1m完成\u{009B}m",
                "错误 完成",
            ),
            (
                "strip-ansi-style \" \x1b[38;2;1;2;3m茶\x1b[0m\t\x1b[4:2m咖啡\x1b[m \"",
                " 茶\t咖啡 ",
            ),
            (
                "去ANSI样式 \x1b[2J原文\\x1b[31m\x1b[31",
                "\x1b[2J原文\\x1b[31m\x1b[31",
            ),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query:?}");
        }
    }

    #[test]
    fn converts_utf16_units_and_requires_ordered_surrogate_pairs() {
        for (input, expected) in [
            ("UTF16编码 北😀", "5317 D83D DE00"),
            ("utf16-hex-decode 0X5317d83dDe00", "北😀"),
            ("UTF16解码 5317\t0xD83D\nDE00", "北😀"),
            ("UTF16编码 “ A ”", "0020 0041 0020"),
            ("UTF16解码 \"\"", ""),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected));
        }
        for (input, expected) in [
            ("UTF16解码 D83", TextError::InvalidHexUtf16Units),
            ("UTF16解码 D83D", TextError::InvalidUtf16),
            ("UTF16解码 DE00 D83D", TextError::InvalidUtf16),
            ("UTF16解码 0000", TextError::NullCharacter),
        ] {
            assert_eq!(transform_text(input), Err(expected));
        }
    }

    #[test]
    fn makes_ascii_and_unicode_whitespace_visible_without_changing_emoji() {
        for (input, expected) in [
            ("显示空白 \" 茶\t椅\u{00A0}咖啡 \"", "␠茶␉椅<U+00A0>咖啡␠"),
            ("show-whitespace \"a\r\nb\nc\rd\"", "a␍␊b␊c␍d"),
            ("显示空白 \"\u{000B}\u{000C}👩‍💻\u{3000}\"", "␋␌👩‍💻<U+3000>"),
            ("显示空白 \"\"", ""),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected));
        }
    }

    #[test]
    fn exports_each_regex_match_as_one_csv_row_with_optional_groups() {
        for (query, expected) in [
            (
                r#"正则取表 "(?<id>[0-9]+):([^;]+)" 001:茶,咖啡;002:梨"#,
                "id,2\r\n001,\"茶,咖啡\"\r\n002,梨",
            ),
            (
                r#"regex-to-csv "([0-9]+)(?:-([A-Z]))?" 007-A 08"#,
                "1,2\r\n007,A\r\n08,\"\"",
            ),
            (r#"正则取表 "(?<id>[0-9]+)" 无编号"#, "id"),
            (
                "正则定位取表 \"ID=(?<id>[0-9]+)\" 前缀 ID=001 ID=002\r\n略过\n\nID=007",
                "原文行号,原文列号,id\r\n1,4,001\r\n1,11,002\r\n4,1,007",
            ),
            (
                r#"正则定位取表 "(?<原文行号>[0-9]+)" 无编号"#,
                "原文行号,原文列号,原文行号（捕获组）",
            ),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        assert_eq!(
            transform_text(r#"正则取表 "[0-9]+" 123"#),
            Err(TextError::MissingRegexCaptures)
        );
        assert_eq!(
            transform_text("正则取表 \"(A.)\" A\0"),
            Err(TextError::NullCharacter)
        );
    }

    #[test]
    fn decorates_each_line_and_bounds_the_expanded_text() {
        for (query, expected) in [
            ("逐行加前缀 \"- \" \"苹果\r\n\r\n梨\"", "- 苹果\n- \n- 梨"),
            ("逐行加后缀 \"。\" 苹果\n梨", "苹果。\n梨。"),
            ("prefix-lines \"\\t\" \" a \n b \"", "\t a \n\t b "),
            ("suffix-lines \"!\" \"\"", ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        let large = format!("逐行加前缀 \"{}\" {}", "x".repeat(1024), "A\n".repeat(1100));
        assert_eq!(transform_text(&large), Err(TextError::ResultTooLarge));
    }

    #[test]
    fn splits_text_on_regex_matches_and_preserves_empty_fields() {
        for (query, expected) in [
            (
                r#"正则拆分成行 "[,;\\s]+" 苹果, 梨;茶  咖啡"#,
                "苹果\n梨\n茶\n咖啡",
            ),
            (r#"regex-split-lines "[,;]" ",甲,;乙;" "#, "\n甲\n\n乙\n"),
            (r#"正则拆分成行 "\\d+" 北京"#, "北京"),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        assert_eq!(
            transform_text(r#"正则拆分成行 "[" 北京"#),
            Err(TextError::InvalidRegex)
        );
    }

    #[test]
    fn unions_line_sets_and_keeps_lines_unique_to_either_group_in_order() {
        for (query, expected) in [
            (r#"行并集 "A\r\nB\nA" "B\nC\nc""#, "A\nB\nC\nc"),
            (r#"行对称差 "A\nB\nA\nX " "B\nC\nX\nC""#, "A\nX \nC\nX"),
            (r#"union-lines "" "梨\n梨""#, "梨"),
            (r#"symmetric-difference-lines "梨\n茶" "茶\n梨""#, ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
    }

    #[test]
    fn chains_text_operations_without_reinterpreting_intermediate_whitespace_or_quotes() {
        let cleanup = "依次处理 [\"逐行去空白\",\"去空行\",\"按行去重\",\"自然排序\"] \" report10 \nreport2\n\nreport2\n\"";
        assert_eq!(transform_text(cleanup).as_deref(), Ok("report2\nreport10"));
        let quoted = r#"依次处理 ["大写","JSON转义","JSON还原"] " a"b ""#;
        assert_eq!(transform_text(quoted).as_deref(), Ok(" A\"B "));
        assert_eq!(
            transform_text("依次处理 [\"去空行\",\"JSON转义\"] \" \n \"").as_deref(),
            Ok("\"\"")
        );
        assert_eq!(
            transform_text("依次处理 [] 原文"),
            Err(TextError::PipelineArguments)
        );
        assert!(matches!(
            transform_text("依次处理 [\"大写\",\"依次处理\"] 原文"),
            Err(TextError::PipelineStep { index: 2, .. })
        ));
        let large = format!(
            "依次处理 [\"utf8编码\"] {}",
            "A".repeat(MAX_EXPANDED_TEXT_BYTES / 2)
        );
        assert!(matches!(
            transform_text(&large),
            Err(TextError::PipelineStep { index: 1, .. })
        ));
    }

    #[test]
    fn strips_trailing_whitespace_without_changing_indentation_or_newlines() {
        let (_, query) = super::super::scope::scoped_query(concat!(
            "文本: 逐行去尾空白\r\n",
            "  中  文 \t\r\n \t\r\t梨\u{3000}\u{2028} 茶 \u{2029} 尾\t ",
        ))
        .unwrap();
        assert_eq!(
            transform_text(query).as_deref(),
            Ok("  中  文\r\n\r\t梨\u{2028} 茶\u{2029} 尾")
        );
        assert_eq!(transform_text("trim-line-ends \t ").as_deref(), Ok(""));
        assert_eq!(
            transform_text("依次处理 [\"逐行去尾空白\"] \"  甲 \t\r\n 乙\t\"").as_deref(),
            Ok("  甲\r\n 乙")
        );
    }

    #[test]
    fn trims_leading_whitespace_or_both_edges_without_normalizing_line_endings() {
        let (_, query) = super::super::scope::scoped_query(
            "文本: 逐行去首空白\r\n\u{a0}甲 \t\r\n \t\r\t乙 \u{2028} 茶\t ",
        )
        .unwrap();
        assert_eq!(
            transform_text(query).as_deref(),
            Ok("甲 \t\r\n\r乙 \u{2028}茶\t "),
        );
        assert_eq!(
            transform_text("依次处理 [\"逐行去两端空白\"] \"  甲 一 \t\r\n 乙\t\"").as_deref(),
            Ok("甲 一\r\n乙"),
        );
        assert_eq!(
            transform_text("trim-line-edges  茶\t\u{2029}\u{3000}梨 ").as_deref(),
            Ok("茶\u{2029}梨"),
        );
    }

    #[test]
    fn slices_line_graphemes_and_preserves_each_line_ending() {
        assert_eq!(
            transform_text("逐行截取 2-3 \"A👩‍💻e\u{301}Z\r\n北\r甲乙丙丁\n\"").as_deref(),
            Ok("👩‍💻e\u{301}\r\n\r乙丙\n")
        );
        assert_eq!(
            transform_text("slice-lines 2 ABC\nXYZ").as_deref(),
            Ok("B\nY")
        );
        assert_eq!(
            transform_text("逐行截取 -2..-1 \"A👩‍💻e\u{301}\r\n北\r\n\r\n\"").as_deref(),
            Ok("👩‍💻e\u{301}\r\n北\r\n\r\n")
        );
        assert_eq!(
            transform_text("逐行截取 2..-2 A👩‍💻e\u{301}Z\n北").as_deref(),
            Ok("👩‍💻e\u{301}\n")
        );
        assert_eq!(
            transform_text("逐行截取 -1 A👩‍💻\n北").as_deref(),
            Ok("👩‍💻\n北")
        );
        assert_eq!(transform_text("逐行截取 -3 A👩‍💻").as_deref(), Ok(""));
        for range in [
            "0", "3-2", "1-2-3", "一", "-0", "2...-1", "-1..-2", "-+1", "1--2",
        ] {
            assert_eq!(
                transform_text(&format!("逐行截取 {range} 文本")),
                Err(TextError::InvalidGraphemeRange)
            );
        }
    }

    #[test]
    fn pads_each_text_line_by_code_points_without_changing_its_ending() {
        for (query, expected) in [
            (
                "左填充 [4,\"0\"] \"7\r\n42\u{2028}\r甲乙丙丁戊\u{2029}\"",
                "0007\r\n0042\u{2028}0000\r甲乙丙丁戊\u{2029}",
            ),
            ("right-pad-lines [3,\"·\"] e\u{301}\n😀", "e\u{301}·\n😀··"),
            ("左填充 [0,\"0\"] 原文", "原文"),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        for parameters in [r#"[4097,"0"]"#, r#"[-1,"0"]"#, r#"[2,"00"]"#, r#"[2,"\n"]"#] {
            assert_eq!(
                transform_text(&format!("左填充 {parameters} 文本")),
                Err(TextError::LinePaddingArguments)
            );
        }
        let long = format!("右填充 [4096,\"😀\"] \"{}\"", "x\n".repeat(80));
        assert_eq!(transform_text(&long), Err(TextError::ResultTooLarge));
    }

    #[test]
    fn renders_each_line_with_its_number_and_literal_braces() {
        let input = "逐行模板 \"{序号}. {{{行}}} | {行}\" \"苹果\r\n\r\n{序号}\"";
        assert_eq!(
            transform_text(input).as_deref(),
            Ok("1. {苹果} | 苹果\n2. {} | \n3. {{序号}} | {序号}")
        );
        for query in ["逐行模板 \"{标题}\" 茶", "逐行模板 \"}\" 茶"] {
            assert_eq!(transform_text(query), Err(TextError::InvalidLineTemplate));
        }
        let large = format!(
            "逐行模板 \"{}{{行}}\" {}",
            "x".repeat(1024),
            "甲\n".repeat(1100)
        );
        assert_eq!(transform_text(&large), Err(TextError::ResultTooLarge));
    }

    #[test]
    fn removes_one_literal_line_affix_and_preserves_line_endings() {
        for (query, expected) in [
            (
                "逐行去前缀 \"- \" \"- 甲\r\n\r\n乙\n- - 丙\n\"",
                "甲\r\n\r\n乙\n- 丙\n",
            ),
            (
                "strip-line-suffix \"。\" \"甲。\r\n乙\n丙。。\n\"",
                "甲\r\n乙\n丙。\n",
            ),
            ("逐行去后缀 \" \" \"甲 \n乙\"", "甲\n乙"),
            ("逐行去前缀 \"\" \" 甲\n\"", " 甲\n"),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
    }

    #[test]
    fn limits_each_empty_line_run_without_rewriting_retained_line_endings() {
        assert_eq!(
            transform_text("空行上限 2 \"甲\r\n\r\n \t\r\n\r乙\n\n\n\n丙\n\n\n\"").as_deref(),
            Ok("甲\r\n\r\n \t\r\n乙\n\n\n丙\n\n\n")
        );
        assert_eq!(
            transform_text("limit-empty-lines 0 \"甲\r\n\r\n\t\r乙 \n\"").as_deref(),
            Ok("甲\r\n乙 \n")
        );
        assert_eq!(
            transform_text("空行上限 -1 内容"),
            Err(TextError::EmptyLineLimit)
        );
        let unlimited = format!("空行上限 {} \" 甲\n\n\n乙 \"", usize::MAX);
        assert_eq!(transform_text(&unlimited).as_deref(), Ok(" 甲\n\n\n乙 "));
    }

    #[test]
    fn reports_byte_and_codepoint_positions_of_all_logical_line_breaks() {
        let (_, query) = super::super::scope::scoped_query(
            "文本: 换行位置CSV\r\n甲\r\nb\r中\n\u{2028}\u{2029}\n",
        )
        .unwrap();
        assert_eq!(
            transform_text(query).as_deref(),
            Ok(concat!(
                "行号,换行类型,字节位置,码位位置",
                "\r\n1,CRLF,4,2",
                "\r\n2,CR,7,5",
                "\r\n3,LF,11,7",
                "\r\n4,LS,12,8",
                "\r\n5,PS,15,9",
                "\r\n6,LF,18,10",
            )),
        );
        assert_eq!(
            transform_text("line-break-positions-csv 中文").as_deref(),
            Ok("行号,换行类型,字节位置,码位位置")
        );
    }

    #[test]
    fn counts_and_converts_mixed_line_endings_including_terminal_blank_lines() {
        let mixed = "\" 甲\r\n乙\r\r丙\n\n\"";
        assert_eq!(
            transform_text(&format!("换行统计 {mixed}")).as_deref(),
            Ok("CRLF 1 · LF 2 · CR 2")
        );
        assert_eq!(
            transform_text(&format!("转换换行 LF {mixed}")).as_deref(),
            Ok(" 甲\n乙\n\n丙\n\n")
        );
        assert_eq!(
            transform_text(&format!("convert-line-endings crlf {mixed}")).as_deref(),
            Ok(" 甲\r\n乙\r\n\r\n丙\r\n\r\n")
        );
        assert_eq!(
            transform_text("换行统计 不换行\u{2028}另一段").as_deref(),
            Ok("CRLF 0 · LF 0 · CR 0")
        );
        assert_eq!(
            transform_text("转换换行 CR 文本"),
            Err(TextError::InvalidLineEnding)
        );
    }

    #[test]
    fn finds_common_line_prefixes_and_suffixes_on_grapheme_boundaries() {
        for (query, expected) in [
            ("公共前缀 Report-01\nReport-02\nReport-10", "Report-"),
            ("公共后缀 image-01.png\nphoto-02.png\nscan-03.png", ".png"),
            ("公共前缀 👩‍💻1\n👩‍💻2", "👩‍💻"),
            ("公共前缀 👩‍💻1\n👩1", ""),
            (
                "公共后缀 x\u{00A0}e\u{301}\ny\u{00A0}e\u{301}",
                "\u{00A0}e\u{301}",
            ),
            ("公共前缀 A\n\nA", ""),
            ("公共前缀 report\nReport", ""),
            ("公共后缀 \"唯一一行\n\"", "唯一一行"),
            ("公共后缀 \"\"", ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected));
        }
    }

    #[test]
    fn compresses_leading_indentation_without_changing_its_display_columns() {
        let (_, query) = super::super::scope::scoped_query(
            "文本: 缩进转制表符 4\r\n \t  中\tX \r\n      y\t\n\t    \u{2029}    Z ",
        )
        .unwrap();
        assert_eq!(
            transform_text(query).as_deref(),
            Ok("\t  中\tX \r\n\t  y\t\n\t\t\u{2029}\tZ ")
        );
        assert_eq!(
            transform_text(&format!("unexpand-indent {}   \t\t ", usize::MAX)).as_deref(),
            Ok("\t\t ")
        );
        assert_eq!(
            transform_text("unexpand-indent 4  \u{a0} A").as_deref(),
            Ok(" \u{a0} A")
        );
    }

    #[test]
    fn expands_only_leading_tabs_without_rewriting_original_line_endings() {
        let (_, query) = super::super::scope::scoped_query(
            "文本: 缩进转空格 4\r\n \t  中\tX \r\n\tY\t\n\t \u{2029} \u{a0}Z\t",
        )
        .unwrap();
        assert_eq!(
            transform_text(query).as_deref(),
            Ok("      中\tX \r\n    Y\t\n     \u{2029} \u{a0}Z\t"),
        );
        assert_eq!(
            transform_text(&format!("expand-indent {} \t\tX", usize::MAX)),
            Err(TextError::ResultTooLarge),
        );
    }

    #[test]
    fn expands_tabs_to_the_next_codepoint_stop_without_rewriting_line_endings() {
        assert_eq!(
            transform_text("展开制表符 4 \ta\tb\r\n北\t站\rA😀\t后\u{2028}1234\t\r").as_deref(),
            Ok("    a   b\r\n北   站\rA😀  后\u{2028}1234    \r")
        );
        assert_eq!(transform_text("expand-tabs 2\r\n\t ").as_deref(), Ok("   "));
        let (_, query) = super::super::scope::scoped_query("文本: 展开制表符 4 \tA\t ").unwrap();
        assert_eq!(transform_text(query).as_deref(), Ok("    A    "));
        let now = chrono::DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z").unwrap();
        let (output, _) = super::super::data_pipeline::transform_data_pipeline(
            r#"["文本: JSON还原","文本: 展开制表符 4","文本: UTF8编码"] "a\tb""#,
            now,
        )
        .unwrap();
        assert_eq!(output, "61 20 20 20 62");
        assert_eq!(
            transform_text("expand-tabs 0 a\tb"),
            Err(TextError::InvalidTabWidth)
        );
        assert_eq!(
            transform_text(&format!("expand-tabs {} \t", usize::MAX)),
            Err(TextError::ResultTooLarge)
        );
    }

    #[test]
    fn reports_original_indent_counts_and_resulting_display_columns() {
        let (_, query) =
            super::super::scope::scoped_query("文本: 缩进列宽CSV 4 \t  A \r\n  \r\n\tZ\u{2029}\t ")
                .unwrap();
        assert_eq!(
            transform_text(query).as_deref(),
            Ok("行号,缩进列宽,空格数,制表符数\r\n1,6,2,1\r\n2,2,2,0\r\n3,4,0,1\r\n4,5,1,1")
        );
        assert_eq!(
            transform_text(&format!("indent-width-csv {} \t\tX", usize::MAX)),
            Err(TextError::ResultTooLarge)
        );
    }

    #[test]
    fn reports_display_columns_with_tab_stops_and_preserved_line_whitespace() {
        let (_, query) = super::super::scope::scoped_query(
            "文本: 显示列宽CSV 4 中\tX\r\n👩‍💻\t\r\n\re\u{301}\t \u{2028}茶 ",
        )
        .unwrap();
        let result = text_csv_report(query).unwrap().unwrap();
        assert_eq!(result, "行号,显示列宽\r\n1,5\r\n2,4\r\n3,0\r\n4,5\r\n5,3");
        assert_eq!(
            transform_text("display-width-csv 4\r\n１\t").as_deref(),
            Ok("行号,显示列宽\r\n1,4")
        );
        assert_eq!(
            transform_text(&format!("display-width-csv {} \tX", usize::MAX)),
            Err(TextError::ResultTooLarge)
        );
    }

    #[test]
    fn expands_tabs_using_unicode_display_width_for_complete_sequences() {
        let (_, query) = super::super::scope::scoped_query(
            "文本: 按显示宽度展开制表符 4 中\t👩‍💻\tX\r\ne\u{301}\tY\u{2029}A\t ",
        )
        .unwrap();
        assert_eq!(
            transform_text(query).as_deref(),
            Ok("中  👩‍💻  X\r\ne\u{301}   Y\u{2029}A    ")
        );
        assert_eq!(
            transform_text("expand-display-tabs 4 １２\tX\t").as_deref(),
            Ok("１２    X   ")
        );
        assert_eq!(
            transform_text("expand-display-tabs 4 中文").as_deref(),
            Ok("中文")
        );
        assert_eq!(
            transform_text(&format!("expand-display-tabs {} 中\t", usize::MAX)),
            Err(TextError::ResultTooLarge)
        );
    }

    #[test]
    fn strips_only_matching_common_indentation_and_keeps_line_endings() {
        for (query, expected) in [
            (
                "去公共缩进 \"    甲\r\n      乙\r\n\r\n    丙\n\"",
                "甲\r\n  乙\r\n\r\n丙\n",
            ),
            ("dedent \"\t  甲\n\t  \t乙\"", "甲\n\t乙"),
            ("dedent \"   甲\n\t乙\"", "   甲\n\t乙"),
            ("dedent \" \n\t\"", " \n\t"),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected));
        }
    }

    #[test]
    fn summarizes_each_contiguous_line_change_as_a_csv_block() {
        let query = r#"差异块CSV "表头\n旧值\n保留\n删掉" "新增\n表头\n新值\n保留""#;
        let expected = "原起行,删除行数,新起行,新增行数\r\n1,0,1,1\r\n2,1,3,1\r\n4,1,5,0";
        assert_eq!(transform_text(query).as_deref(), Ok(expected));
        assert_eq!(text_csv_report(query).unwrap().as_deref(), Ok(expected));
        assert_eq!(
            transform_text(r#"diff-blocks-csv "一\n二" "一\n二\n末尾""#).as_deref(),
            Ok("原起行,删除行数,新起行,新增行数\r\n3,0,3,1"),
        );
        assert_eq!(
            transform_text(r#"差异块CSV "相同\r\n" "相同""#).as_deref(),
            Ok("原起行,删除行数,新起行,新增行数"),
        );
    }

    #[test]
    fn reports_line_insertions_and_deletions_with_repetitions_and_blank_lines() {
        for (query, expected) in [
            (
                r#"逐行比较 "苹果\n梨\n茶" "苹果\n柿子\n茶""#,
                "  苹果\n- 梨\n+ 柿子\n  茶",
            ),
            (r#"diff-lines "a\n\na\n" "a\r\na""#, "  a\n- \n  a"),
            (r#"diff-lines "" " a ""#, "+  a "),
            (r#"diff-lines "b\na" "a\nb""#, "- b\n  a\n+ b"),
            (r#"diff-lines "甲\r\n乙\r\n" "甲\n乙""#, "两组文本各行相同"),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected));
        }
        let oversize = format!("diff-lines \"{}\" \"\"", "a\\n".repeat(MAX_DIFF_LINES + 1));
        assert_eq!(transform_text(&oversize), Err(TextError::TooManyDiffLines));
        assert_eq!(
            transform_text(r#"逐行比较 "一" 二"#),
            Err(TextError::InvalidLineComparison)
        );
    }

    #[test]
    fn exports_only_changed_lines_and_the_requested_surrounding_context() {
        let pair = r#" "远处\n表头\n旧值\n保留\n较远" "远处\n表头\n新值\n保留\n较远""#;
        let expected = concat!(
            "操作,原行号,新行号,内容\r\n",
            "相同,2,2,表头\r\n",
            "删除,3,\"\",旧值\r\n",
            "新增,\"\",3,新值\r\n",
            "相同,4,4,保留",
        );
        let query = format!("差异上下文CSV [1,1]{pair}");
        assert_eq!(transform_text(&query).as_deref(), Ok(expected));
        assert_eq!(text_csv_report(&query), Some(Ok(expected.to_owned())));
        assert_eq!(
            transform_text(&format!("DIFF-CONTEXT-CSV [0,0]{pair}")).as_deref(),
            Ok("操作,原行号,新行号,内容\r\n删除,3,\"\",旧值\r\n新增,\"\",3,新值"),
        );
        assert_eq!(
            transform_text(r#"差异上下文CSV [3,3] "同" "同""#).as_deref(),
            Ok("操作,原行号,新行号,内容"),
        );
        assert_eq!(
            transform_text(r#"差异上下文CSV [-1,0] "旧值" "新值""#),
            Err(TextError::DiffContextArguments),
        );
    }

    #[test]
    fn exports_line_comparisons_with_one_based_offsets_and_escaped_values() {
        for (query, expected) in [
            (
                r#"逐行比较CSV "苹果\n带,逗号\n茶" "苹果\r\n\r\n茶""#,
                "操作,原行号,新行号,内容\r\n相同,1,1,苹果\r\n删除,2,\"\",\"带,逗号\"\r\n新增,\"\",2,\"\"\r\n相同,3,3,茶",
            ),
            (
                r#"diff-lines-csv "甲\n甲" "甲""#,
                "操作,原行号,新行号,内容\r\n相同,1,1,甲\r\n删除,2,\"\",甲",
            ),
            (
                r#"diff-lines-csv "同" "同""#,
                "操作,原行号,新行号,内容\r\n相同,1,1,同",
            ),
            (r#"diff-lines-csv "" """#, "操作,原行号,新行号,内容"),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
    }

    #[test]
    fn counts_minimal_edits_in_grapheme_clusters() {
        for (query, expected) in [
            (r#"编辑距离 "kitten" "sitting""#, "3"),
            (r#"编辑距离 "猫👩‍💻" "猫🧑‍💻""#, "1"),
            ("levenshtein \"e\u{301}\" \"é\"", "1"),
            (r#"edit-distance "" "猫👩‍💻""#, "2"),
            (r#"edit-distance "x y" "xy""#, "1"),
            (r#"edit-distance "Tea" "tea""#, "1"),
            (r#"编辑距离 "" """#, "0"),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        let query = format!(
            "编辑距离 \"{}\" \"\"",
            "茶".repeat(MAX_COMPARISON_GRAPHEMES + 1)
        );
        assert_eq!(transform_text(&query), Err(TextError::TooManyEditGraphemes));
    }

    #[test]
    fn finds_the_longest_contiguous_match_on_grapheme_boundaries() {
        for (query, expected) in [
            (
                r#"公共片段 "北京报告2024.txt" "上海报告2024.csv""#,
                "报告2024.",
            ),
            (r#"公共片段 "ab-cd" "cd+ab""#, "ab"),
            (r#"common-substring "1👩‍💻猫" "2👩‍💻猫""#, "👩‍💻猫"),
            (r#"公共片段 "👩‍💻" "👩""#, ""),
            (r#"公共片段 "a-b-c" "abc""#, "a"),
            (r#"公共片段 "Tea" "tea""#, "ea"),
            (r#"公共片段 "茶" """#, ""),
            (r#"公共片段 "xyz" "茶""#, ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }

        let too_long = "茶".repeat(MAX_COMPARISON_GRAPHEMES + 1);
        for query in [
            format!("公共片段 \"{too_long}\" \"茶\""),
            format!("公共片段 \"茶\" \"{too_long}\""),
        ] {
            assert_eq!(
                transform_text(&query),
                Err(TextError::TooManyCommonSubstringGraphemes)
            );
        }
    }

    #[test]
    fn compares_two_quoted_line_lists_and_preserves_first_list_order() {
        for (input, expected) in [
            (
                r#"共有行 "苹果\n梨\n苹果\n茶" "茶\r\n苹果\r\n柿子""#,
                "苹果\n茶",
            ),
            (r#"行差集 "苹果\n梨\n苹果\n茶" "茶\n苹果\n柿子""#, "梨"),
            ("行差集 “A\r\n A\r\nB \r\nA” “A\nB”", " A\nB "),
            (r#"intersect-lines "A\nB" "a""#, ""),
            (r#"subtract-lines "A\nB\nA" """#, "A\nB"),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected), "{input}");
        }
        for (input, error) in [
            ("共有行 \"苹果\"", TextError::IncompleteLineComparison),
            ("共有行 \"苹果\" \"梨", TextError::IncompleteLineComparison),
            ("共有行 \"苹果\" 梨", TextError::InvalidLineComparison),
            (
                "行差集 \"苹果\" \"梨\" \"茶\"",
                TextError::InvalidLineComparison,
            ),
            (r#"行差集 "苹果\u0000" "梨""#, TextError::NullCharacter),
        ] {
            assert_eq!(transform_text(input), Err(error), "{input}");
        }
    }

    #[test]
    fn takes_leading_or_trailing_text_lines_in_original_order() {
        for (query, expected) in [
            ("取开头行 2 甲\n乙\n丙", "甲\n乙"),
            ("取末尾行 2 甲\n乙\n丙", "乙\n丙"),
            ("head-lines 3 \"甲\r\n\r\n乙\r\n丙\"", "甲\n\n乙"),
            ("tail-lines 2 \"甲\n乙\n\n\"", "乙\n"),
            ("取末尾行 99 甲", "甲"),
            ("取开头行 1 \"\"", ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected));
        }
        for input in ["取末尾行 0 甲", "取开头行 -1 甲", "取末尾行 两 甲"] {
            assert_eq!(transform_text(input), Err(TextError::EdgeLineCount));
        }
    }

    #[test]
    fn takes_every_nth_line_from_a_one_based_start_and_preserves_empty_lines() {
        for (input, expected) in [
            (
                "间隔取行 2,3 标题\n甲\n略\n略\n乙\n略\n略\n丙",
                "甲\n乙\n丙",
            ),
            ("stride-lines 2，2 \"a\r\n\r\nb\r\n c \r\nd\"", "\n c "),
            ("间隔取行 3,1 甲\n乙\n丙\n丁", "丙\n丁"),
            ("间隔取行 1,99 甲\n乙\n丙", "甲"),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected), "{input}");
        }
        for input in [
            "间隔取行 2 甲",
            "间隔取行 0,2 甲",
            "间隔取行 1,0 甲",
            "间隔取行 1,-1 甲",
        ] {
            assert_eq!(
                transform_text(input),
                Err(TextError::InvalidLineStep),
                "{input}"
            );
        }
        assert_eq!(
            transform_text("间隔取行 5,2 甲\n乙"),
            Err(TextError::MissingLine)
        );
    }

    #[test]
    fn picks_one_based_line_ranges_in_source_order_without_repeats() {
        assert_eq!(
            transform_text("取行 4-5,2-4,2 顶行\r\n 二 \r\n\r\n四\r\n五\r\n末行").as_deref(),
            Ok(" 二 \n\n四\n五")
        );
        assert_eq!(transform_text("pick-lines 1 A\n").as_deref(), Ok("A"));
        assert_eq!(
            transform_text("删行 2,4-5,4 \" A\r\n标题\r\n\r\n四\r\n五\r\n末行 \"").as_deref(),
            Ok(" A\n\n末行 ")
        );
        assert_eq!(transform_text("drop-lines 1-2 A\r\nB").as_deref(), Ok(""));
        for (query, error) in [
            ("取行 0 A", TextError::InvalidLineRange),
            ("取行 2-1 A\nB", TextError::InvalidLineRange),
            ("取行 1, A", TextError::InvalidLineRange),
            ("取行 2 A\n", TextError::MissingLine),
            ("取行 1-9 A\nB", TextError::MissingLine),
            ("删行 2 A", TextError::MissingLine),
        ] {
            assert_eq!(transform_text(query), Err(error), "{query}");
        }
    }

    #[test]
    fn selects_a_one_based_column_in_each_line_including_empty_fields() {
        for (input, expected) in [
            ("取列 \"\\t\" 2 苹果\t42\r\n梨\t7", "42\n7"),
            ("column \"||\" 2 A||||B\nC||D||E", "\nD"),
            ("取列 \",\" 2 \"A, 示例 \"", " 示例 "),
            ("取列 \",\" 3 \"A,B,\nC,D,尾巴\"", "\n尾巴"),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected), "{input}");
        }
        for (input, expected) in [
            ("取列 \",\" 0 A,B", TextError::InvalidColumn),
            ("取列 \",\" 2 A,B\nC", TextError::MissingColumn),
            ("取列 \"\" 1 A,B", TextError::EmptyDelimiter),
        ] {
            assert_eq!(transform_text(input), Err(expected), "{input}");
        }
    }

    #[test]
    fn replaces_each_regex_match_with_expanded_captures_and_bounds_the_result() {
        for (query, expected) in [
            (
                r#"正则替换 "([0-9]{4})/([0-9]{2})/([0-9]{2})" "$1-$2-$3" 2026/11/21、2027/01/02"#,
                "2026-11-21、2027-01-02",
            ),
            (
                r#"regex-replace "(?<name>[A-Z]+)=([0-9]+)" "$${${name}: $2}" A=15"#,
                "${A: 15}",
            ),
            ("正则替换 “\\d+” \"\" 北京42上海", "北京上海"),
            (r#"正则替换 "a" "b" 北京"#, "北京"),
            (r#"正则替换 "x?" "!" ab"#, "!a!b!"),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        for (query, error) in [
            (r#"正则替换 "[" "x" A"#, TextError::InvalidRegex),
            (r#"正则替换 "" "x" A"#, TextError::EmptySearchText),
            (r#"正则替换 "A" "x""#, TextError::IncompleteReplacement),
            (r#"正则替换 "A" "\u0000" A"#, TextError::NullCharacter),
        ] {
            assert_eq!(transform_text(query), Err(error), "{query}");
        }
        let query = format!(
            "正则替换 \"a\" \"{}\" {}",
            "x".repeat(1500),
            "a".repeat(1500)
        );
        assert_eq!(transform_text(&query), Err(TextError::ResultTooLarge));
    }

    #[test]
    fn converts_identifier_styles_with_acronyms_digits_and_combining_marks() {
        for (input, expected) in [
            ("下划线命名 HTTPServer2URL", "http_server2_url"),
            ("snake-case XML-HTTP Request", "xml_http_request"),
            ("小驼峰命名 --HTTP_server-2_URL", "httpServer2Url"),
            ("camel-case user__HTTP_server", "userHttpServer"),
            ("下划线命名 Cafe\u{301}Name", "cafe\u{301}_name"),
            ("下划线命名 用户 ID", "用户_id"),
            ("小驼峰命名 --_--", ""),
            ("短横线命名 HTTPServer2URL", "http-server2-url"),
            ("kebab-case 用户_ID", "用户-id"),
            ("大驼峰命名 http-server2-url", "HttpServer2Url"),
            ("pascal-case cafe\u{301}_name", "Cafe\u{301}Name"),
            ("大驼峰命名 --_--", ""),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected), "{input}");
        }
    }

    #[test]
    fn shows_regex_replacements_at_original_unicode_line_and_column_positions() {
        let query = concat!(
            r#"正则替换明细CSV "ID=(?<id>[0-9]+)" "编号:${id}" 北京 ID=007"#,
            "\r\n🫖 ID=9",
        );
        let expected = "原文行号,原文列号,匹配,替换\r\n1,4,ID=007,编号:007\r\n2,3,ID=9,编号:9";
        assert_eq!(transform_text(query).as_deref(), Ok(expected));
        assert_eq!(text_csv_report(query), Some(Ok(expected.to_owned())));
        assert_eq!(
            transform_text(concat!(r##"REGEX-REPLACEMENT-CSV "(?m)^" "#" 甲"##, "\n乙")).as_deref(),
            Ok("原文行号,原文列号,匹配,替换\r\n1,1,\"\",#\r\n2,1,\"\",#"),
        );
        assert_eq!(
            transform_text(r#"正则替换明细CSV "不存在" "改" 原文"#).as_deref(),
            Ok("原文行号,原文列号,匹配,替换"),
        );
    }

    #[test]
    fn locates_regex_matches_across_mixed_line_separators() {
        let text = "A ID=1\r\n北🎵 ID=2\rID=3\u{2028} 中ID=4\u{2029}ID=5";
        let query = format!(r#"正则定位取表 "ID=([0-9]+)" {text}"#);
        assert_eq!(
            transform_text(&query).as_deref(),
            Ok("原文行号,原文列号,1\r\n1,3,1\r\n2,4,2\r\n3,1,3\r\n4,3,4\r\n5,1,5")
        );
        let query = format!(r#"正则替换明细CSV "ID=([0-9]+)" "编号:$1" {text}"#);
        assert_eq!(
            transform_text(&query).as_deref(),
            Ok(concat!(
                "原文行号,原文列号,匹配,替换",
                "\r\n1,3,ID=1,编号:1\r\n2,4,ID=2,编号:2",
                "\r\n3,1,ID=3,编号:3\r\n4,3,ID=4,编号:4\r\n5,1,ID=5,编号:5",
            ))
        );
        let mut position = MatchPosition::new("A\r\nB");
        for (start, expected) in [(1, (1, 2)), (2, (1, 3)), (3, (2, 1))] {
            position.advance(start);
            assert_eq!((position.line, position.column), expected);
        }
    }

    #[test]
    fn escapes_regex_metacharacters_and_counts_matches_across_lines() {
        assert_eq!(
            transform_text("正则转义 a+b[0]").as_deref(),
            Ok(r"a\+b\[0\]")
        );
        assert_eq!(
            transform_text("正则计数 \"[0-9]+\" A12 B34\nC007").as_deref(),
            Ok("3 处匹配")
        );
        assert_eq!(
            transform_text(r#"regex-count "aa" aaa"#).as_deref(),
            Ok("1 处匹配")
        );
        assert_eq!(
            transform_text(r#"正则计数 "[0-9]+" 没有数字"#).as_deref(),
            Ok("0 处匹配")
        );
    }

    #[test]
    fn counts_nonoverlapping_regex_matches_per_logical_line() {
        let input = "正则逐行计数CSV \"[0-9]+\" \"A12,B34\r\n无编号\u{2028}\nC007\r\"";
        assert_eq!(
            transform_text(input).as_deref(),
            Ok("原行号,匹配次数,原文\r\n1,2,\"A12,B34\"\r\n2,0,无编号\r\n3,0,\"\"\r\n4,1,C007")
        );
        assert_eq!(
            transform_text("regex-line-count-csv \"^\" \"A\rB\"").as_deref(),
            Ok("原行号,匹配次数,原文\r\n1,1,A\r\n2,1,B")
        );
        assert_eq!(
            transform_text("正则逐行计数CSV \"[\" A"),
            Err(TextError::InvalidRegex)
        );
        let input = format!("regex-line-count-csv \"x\" {}", "a".repeat(16 * 1024 + 1));
        assert_eq!(
            transform_text(&input),
            Err(TextError::RegexLineCountInputTooLarge)
        );
    }

    #[test]
    fn extracts_all_nonempty_regex_matches_across_the_input() {
        for (query, expected) in [
            (
                "正则提取全部 “\\d+” 文件 42 大小 12\r\n无编号\r\n文件 007",
                "42\n12\n007",
            ),
            (r#"regex-extract-all "0*" A00B"#, "00"),
            ("regex-extract-all \"(?s)甲.*?乙\" A甲\n乙B", "甲\n乙"),
            (r#"正则提取全部 "[0-9]+" 没有数字"#, ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
    }

    #[test]
    fn counts_whole_regex_capture_text_in_first_occurrence_order_for_ties() {
        let query =
            "正则频数CSV state \"状态(?:=(?<state>[^;]+))?\" 状态=B;状态=A,作业;状态=B;状态;状态=C";
        let expected = "捕获值,次数\r\nB,2\r\n\"A,作业\",1\r\nC,1";
        assert_eq!(transform_text(query).as_deref(), Ok(expected));
        assert_eq!(text_csv_report(query).unwrap().as_deref(), Ok(expected));
        assert_eq!(
            transform_text("正则频数CSV chunk \"(?<chunk>A\\nB)\" A\nB A\nB").as_deref(),
            Ok("捕获值,次数\r\n\"A\nB\",2")
        );
        assert_eq!(
            transform_text("正则频数CSV 0 \".+\" A\0B"),
            Err(TextError::NullCharacter)
        );
        assert_eq!(
            transform_text(r#"REGEX-FREQUENCY-CSV 0 "[0-9]+" 没有数字"#).as_deref(),
            Ok("捕获值,次数")
        );
        assert_eq!(
            transform_text(r#"正则频数CSV unknown "(a)" abc"#),
            Err(TextError::UnknownRegexGroup)
        );
        let large = format!(
            "正则频数CSV 0 \"a\" {}",
            "a".repeat(MAX_REGEX_FREQUENCY_INPUT_BYTES + 1)
        );
        assert_eq!(
            transform_text(&large),
            Err(TextError::RegexFrequencyInputTooLarge)
        );
    }

    #[test]
    fn extracts_a_numbered_or_named_regex_group_in_match_order() {
        for (query, expected) in [
            (r#"正则取组 id "(?<id>[0-9]+)[A-Z]" 001A 002B"#, "001\n002"),
            (r#"regex-capture 2 "([A-Z])([0-9]+)?" A12 B C03"#, "12\n03"),
            (r#"regex-capture 1 "A([0-9]*)" A A7"#, "7"),
            (r#"regex-capture 0 "[A-Z][0-9]+" A7 B03"#, "A7\nB03"),
            (
                "正则取组 1 “文件\\s+([0-9]+)” 文件\r\n004 文件 005",
                "004\n005",
            ),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        for (query, error) in [
            (
                r#"正则取组 无 "(?<id>[0-9]+)" 7"#,
                TextError::UnknownRegexGroup,
            ),
            (r#"正则取组 9 "([0-9]+)" 7"#, TextError::UnknownRegexGroup),
            (r#"正则取组 1 "([0-9]+)""#, TextError::IncompleteRegexGroup),
            (r#"正则取组 1 "[" 7"#, TextError::InvalidRegex),
        ] {
            assert_eq!(transform_text(query), Err(error), "{query}");
        }
    }

    #[test]
    fn extracts_the_first_regex_match_from_each_line_in_order() {
        assert_eq!(
            transform_text("正则提取 “\\d+” 文件 42 大小 12\r\n无编号\r\n文件 007").as_deref(),
            Ok("42\n007")
        );
        assert_eq!(
            transform_text("regex-extract \"[A-Z]+\" aABCdDEF\n2\nDEF").as_deref(),
            Ok("ABC\nDEF")
        );
        assert_eq!(
            transform_text("正则提取 \"[\" 测试"),
            Err(TextError::InvalidRegex)
        );
    }

    #[test]
    fn trims_each_line_and_keeps_internal_spaces_and_blank_rows() {
        for (input, expected) in [
            (
                "逐行去空白 \"\t苹果  \r\n \r\n\u{3000}梨\t  \"",
                "苹果\n\n梨",
            ),
            ("trim-lines \" a  b\n  c\t d \"", "a  b\nc\t d"),
            ("逐行去空白 \"\"", ""),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected), "{input}");
        }
    }

    #[test]
    fn filters_individual_lines_with_a_quoted_regular_expression() {
        for (input, expected) in [
            ("正则保留行 “^\\d+$” 42\r\nA3\r\n007", "42\n007"),
            ("正则排除行 \"^[0-9]+$\" 42\nA3\n007\nA3", "A3\nA3"),
            (
                "keep-regex-lines \"^\\\\p{Han}+$\" 北京\nOslo\n上海",
                "北京\n上海",
            ),
            ("exclude-regex-lines \"(?i)^ok$\" ok\n错误\nOK", "错误"),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected), "{input}");
        }
        for (input, error) in [
            ("正则保留行 \"[\" A", TextError::InvalidRegex),
            ("正则保留行 \"\" A", TextError::EmptySearchText),
            ("正则排除行 “^\\d+", TextError::IncompleteTextArgument),
            ("正则保留行 \"[0-9]{1000000}\" A1", TextError::InvalidRegex),
        ] {
            assert_eq!(transform_text(input), Err(error), "{input}");
        }
    }

    #[test]
    fn converts_ascii_width_including_space_and_preserves_other_characters() {
        for (input, expected) in [
            ("转半角 ＡＢＣ１２３！\u{3000}北京。", "ABC123! 北京。"),
            ("转全角 ABC123! 北京。", "ＡＢＣ１２３！\u{3000}北京。"),
            ("halfwidth \"\u{3000}！～ｶ−\t\n\u{3000}\"", " !~ｶ−\t\n "),
            ("fullwidth \" !~ｶ−\t\n \"", "\u{3000}！～ｶ−\t\n\u{3000}"),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected), "{input}");
        }
    }

    #[test]
    fn sorts_signed_rational_lines_without_rounding_or_rewriting_equal_values() {
        let numbers = "2e0\r\n-1/2\r\n1.50\r\n3/2\r\n1.499999999999999999";
        assert_eq!(
            transform_text(&format!("数值排序 {numbers}")).as_deref(),
            Ok("-1/2\n1.499999999999999999\n1.50\n3/2\n2e0")
        );
        assert_eq!(
            transform_text(&format!("sort-numeric-desc {numbers}")).as_deref(),
            Ok("2e0\n1.50\n3/2\n1.499999999999999999\n-1/2")
        );
        assert_eq!(
            transform_text("数值排序 \" 2 \n 1 \"").as_deref(),
            Ok(" 1 \n 2 ")
        );
        assert_eq!(
            transform_text("数值排序 2\n未知"),
            Err(TextError::InvalidNumberLine)
        );
    }

    #[test]
    fn sorts_digit_runs_by_value_and_keeps_equivalent_lines_in_input_order() {
        assert_eq!(
            transform_text("自然排序 照片10\r\n照片02\r\n照片1\r\n照片2").as_deref(),
            Ok("照片1\n照片02\n照片2\n照片10")
        );
        assert_eq!(
            transform_text("natural-sort p2-q10\np02-q2\np2-q02\np1").as_deref(),
            Ok("p1\np02-q2\np2-q02\np2-q10")
        );
        assert_eq!(
            transform_text("自然排序 p1000000000000000000000000000000000000000\np999999999999999999999999999999999999999\np0\np00").as_deref(),
            Ok("p0\np00\np999999999999999999999999999999999999999\np1000000000000000000000000000000000000000")
        );
        assert_eq!(transform_text("按行排序 p2\np10").as_deref(), Ok("p10\np2"));
    }

    #[test]
    fn round_trips_utf8_bytes_in_hex_and_validates_decoded_text() {
        for (query, expected) in [
            ("UTF8编码 北京", "E5 8C 97 E4 BA AC"),
            ("UTF8编码 “ A ”", "20 41 20"),
            ("UTF8解码 e58c97 E4BAAC", "北京"),
            ("utf8-hex-decode 0xf0 0X9F\r\n98 80", "😀"),
            ("UTF8解码 20 41 20", " A "),
            ("UTF8编码 \"\"", ""),
            ("UTF8解码 \"\"", ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        for (query, error) in [
            ("UTF8解码 4 1", TextError::InvalidHexBytes),
            ("UTF8解码 0x", TextError::InvalidHexBytes),
            ("UTF8解码 +A", TextError::InvalidHexBytes),
            ("UTF8解码 FF", TextError::InvalidUtf8),
            ("UTF8解码 E5 8C", TextError::InvalidUtf8),
            ("UTF8解码 00", TextError::NullCharacter),
        ] {
            assert_eq!(transform_text(query), Err(error), "{query}");
        }
    }

    #[test]
    fn sorts_lines_by_grapheme_count_and_preserves_input_order_for_equal_lengths() {
        assert_eq!(
            transform_text("按长度排序 医生\r\ne\u{0301}\n👩‍💻\nABC").as_deref(),
            Ok("e\u{0301}\n👩‍💻\n医生\nABC")
        );
        assert_eq!(
            transform_text("sort-line-length-desc \"医生\ne\u{0301}\n\n👩‍💻\nABC\"").as_deref(),
            Ok("ABC\n医生\ne\u{0301}\n👩‍💻\n")
        );
    }

    #[test]
    fn edits_pasted_lines_without_changing_text_on_each_line() {
        for (query, expected) in [
            ("按行去重 菠萝\r\n苹果\n菠萝\n苹果 ", "菠萝\n苹果"),
            ("按行去重留末 茶\r\n咖啡\n茶\n水\n茶", "咖啡\n水\n茶"),
            ("unique-lines-last \"A\nA \nA\nB\"", "A \nA\nB"),
            ("unique-lines-last \"A\n\nB\n\nC\"", "A\nB\n\nC"),
            ("依次处理 [\"按行去重留末\",\"大写\"] a\nb\na", "B\nA"),
            ("按行排序 B\r\nA\nb\nA", "A\nA\nB\nb"),
            ("按行倒序 \" 甲\r\n\r\n乙 \n丙\"", "丙\n乙 \n\n 甲"),
            ("reverse-lines \"\"", ""),
            ("去空行 \" 甲\r\n  \t\r\n乙 \n\n丙\"", " 甲\n乙 \n丙"),
            ("按行去重 \"A\nA \nA\"", "A\nA "),
            ("去空行 \"\n\t\n \"", ""),
            (
                "合并空行 \" 甲\r\n\r\n \t\r乙 \n\n\n丙\"",
                " 甲\r\n\r\n乙 \n\n丙",
            ),
            (
                "collapse-empty-lines \"\t\r\n\n甲\r\r\n\n\"",
                "\t\r\n甲\r\r\n",
            ),
            ("合并空行 \"甲\n \t\n \t\"", "甲\n \t\n"),
            ("合并空行 \"\"", ""),
            ("按行编号 \" 甲\r\n\r\n乙 \"", "1\t 甲\n2\t\n3\t乙 "),
            ("number-lines \"A\n\"", "1\tA"),
            (
                "按行计数 梨\n苹果\n梨\n苹果\n苹果\n桃",
                "3\t苹果\n2\t梨\n1\t桃",
            ),
            (
                "line-counts \"B\r\nA\nB\nA\nA \n\n\"",
                "2\tB\n2\tA\n1\tA \n1\t",
            ),
            ("按行计数 \"\"", ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
    }

    #[test]
    fn encodes_and_decodes_rfc_base32_and_validates_padding_bits() {
        let alphabet = Base32Alphabet::Standard;
        for (plain, encoded) in [
            ("", ""),
            ("f", "MY======"),
            ("fo", "MZXQ===="),
            ("foo", "MZXW6==="),
            ("foob", "MZXW6YQ="),
            ("fooba", "MZXW6YTB"),
            ("foobar", "MZXW6YTBOI======"),
        ] {
            assert_eq!(encode_base32(plain.as_bytes(), alphabet), encoded);
            assert_eq!(decode_base32(encoded, alphabet).as_deref(), Ok(plain));
            let lowercase = encoded.trim_end_matches('=').to_ascii_lowercase();
            assert_eq!(decode_base32(&lowercase, alphabet).as_deref(), Ok(plain));
        }
        let text = " 北京🫖 ";
        assert_eq!(
            decode_base32(&encode_base32(text.as_bytes(), alphabet), alphabet).as_deref(),
            Ok(text)
        );
        assert_eq!(
            transform_text("BASE32解码 \"mz\r\nxw6===\"").as_deref(),
            Ok("foo")
        );
        for malformed in ["M", "MZ======", "MY===", "M=Y=====", "1A", "MY======A", "="] {
            assert_eq!(
                decode_base32(malformed, alphabet),
                Err(TextError::InvalidBase32),
                "{malformed}"
            );
        }
        assert_eq!(
            decode_base32("74======", alphabet),
            Err(TextError::InvalidUtf8)
        );
        assert_eq!(
            decode_base32("AA======", alphabet),
            Err(TextError::NullCharacter)
        );
    }

    #[test]
    fn encodes_and_decodes_the_extended_hex_base32_alphabet() {
        let alphabet = Base32Alphabet::ExtendedHex;
        for (plain, encoded) in [
            ("", ""),
            ("f", "CO======"),
            ("fo", "CPNG===="),
            ("foo", "CPNMU==="),
            ("foob", "CPNMUOG="),
            ("fooba", "CPNMUOJ1"),
            ("foobar", "CPNMUOJ1E8======"),
        ] {
            assert_eq!(encode_base32(plain.as_bytes(), alphabet), encoded);
            assert_eq!(decode_base32(encoded, alphabet).as_deref(), Ok(plain));
        }
        assert_eq!(
            transform_text("Base32Hex编码 foo").as_deref(),
            Ok("CPNMU===")
        );
        assert_eq!(
            transform_text("Base32Hex解码 \"cp\nnmu\"").as_deref(),
            Ok("foo")
        );
        assert_eq!(
            decode_base32("VS======", alphabet),
            Err(TextError::InvalidUtf8)
        );
        assert_eq!(
            decode_base32("00======", alphabet),
            Err(TextError::NullCharacter)
        );
        for input in ["WO======", "CPNMV===", "CPNMU=", "C=O====="] {
            assert_eq!(
                decode_base32(input, alphabet),
                Err(TextError::InvalidBase32)
            );
        }
    }

    #[test]
    fn base64_handles_utf8_both_alphabets_and_wrapped_input() {
        for (input, expected) in [
            ("Base64编码 北京", "5YyX5Lqs"),
            ("Base64解码 5YyX\r\n5Lqs", "北京"),
            ("Base64编码 😀", "8J+YgA=="),
            ("Base64解码 8J+YgA", "😀"),
            ("Base64URL编码 😀", "8J-YgA"),
            ("Base64URL解码 8J-YgA==", "😀"),
            (r#"base64-encode " a ""#, "IGEg"),
            (r#"base64-decode """#, ""),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected), "{input}");
        }
        for input in [
            "Base64解码 8J-YgA",
            "Base64URL解码 8J+YgA",
            "Base64解码 AB==",
            "Base64解码 AA=",
        ] {
            assert_eq!(
                transform_text(input),
                Err(TextError::InvalidBase64),
                "{input}"
            );
        }
        assert_eq!(
            transform_text("Base64解码 /w=="),
            Err(TextError::InvalidUtf8)
        );
        assert_eq!(
            transform_text("Base64解码 AA=="),
            Err(TextError::NullCharacter)
        );
    }

    #[test]
    fn formats_windows_program_arguments_including_empty_strings_and_trailing_slashes() {
        assert_eq!(
            transform_text(r#"Windows参数 ["--input","C:\\带 空格\\","say \"Hi\"",""]"#).as_deref(),
            Ok(r#"--input "C:\带 空格\\" "say \"Hi\"" """#)
        );
        assert_eq!(transform_text("windows-arguments []").as_deref(), Ok(""));
        assert_eq!(
            transform_text(r#"Windows参数 ["a\u0000b"]"#),
            Err(TextError::ArgumentNull)
        );
        assert_eq!(
            transform_text("Windows参数 [42]"),
            Err(TextError::ArgumentArray)
        );
        let oversized = format!("Windows参数 [\"{}\"]", "😺".repeat(16_384));
        assert_eq!(
            transform_text(&oversized),
            Err(TextError::WindowsCommandLimit)
        );
    }

    #[test]
    fn quotes_posix_shell_arguments_without_expanding_their_contents() {
        assert_eq!(
            transform_text(r#"POSIX参数 ["O'Brien","$HOME","a b\\","line\nbreak",""]"#).as_deref(),
            Ok("'O'\\''Brien' '$HOME' 'a b\\' 'line\nbreak' ''")
        );
        assert_eq!(transform_text("posix-arguments []").as_deref(), Ok(""));
        assert_eq!(
            transform_text(r#"POSIX参数 ["a\u0000b"]"#),
            Err(TextError::ArgumentNull)
        );
        assert_eq!(
            transform_text("POSIX参数 [1]"),
            Err(TextError::ArgumentArray)
        );
        let large = format!(
            r#"POSIX参数 ["{}"]"#,
            "'".repeat(MAX_EXPANDED_TEXT_BYTES / 4)
        );
        assert_eq!(transform_text(&large), Err(TextError::ResultTooLarge));
    }

    #[test]
    fn creates_literal_powershell_string_arrays_with_straight_and_curved_quotes() {
        assert_eq!(
            transform_text(r#"PowerShell数组 ["O'Brien","‘北’","$HOME","C:\\a b\\",""]"#)
                .as_deref(),
            Ok(r#"@('O''Brien', '‘‘北’’', '$HOME', 'C:\a b\', '')"#)
        );
        assert_eq!(
            transform_text(r#"powershell-array ["分行\r\n原文"]"#).as_deref(),
            Ok("@('分行\r\n原文')")
        );
        assert_eq!(transform_text("PowerShell数组 []").as_deref(), Ok("@()"));
        assert_eq!(
            transform_text(r#"PowerShell数组 ["a\u0000b"]"#),
            Err(TextError::ArgumentNull)
        );
    }

    #[test]
    fn quotes_and_decodes_json_strings_with_unicode_and_control_characters() {
        for (query, expected) in [
            (r#"JSON转义 他写下 "你好""#, r#""他写下 \"你好\"""#),
            ("JSON转义 “ 甲\r\n乙\t ”", r#"" 甲\r\n乙\t ""#),
            (r#"JSON还原 "\u4F60\n好""#, "你\n好"),
            (r#"json-unquote "He said \"hi\"""#, r#"He said "hi""#),
            ("json-quote \"\"", "\"\""),
            ("JSON还原 \"\"", ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        for query in [
            "JSON还原 123",
            r#"JSON还原 ["你好"]"#,
            r#"JSON还原 "\uD800""#,
            r#"JSON还原 "A" "B""#,
        ] {
            assert_eq!(
                transform_text(query),
                Err(TextError::InvalidJsonString),
                "{query}"
            );
        }
        assert_eq!(
            transform_text(r#"JSON还原 "\u0000""#),
            Err(TextError::NullCharacter)
        );
    }

    #[test]
    fn lists_markdown_heading_levels_and_source_lines_outside_fences() {
        let query = concat!(
            "Markdown标题CSV\r\n",
            "  ## 茶,咖啡 ###\r\n",
            "    # 缩进代码\r",
            "````rust\n",
            "# 围栏内容\r\n",
            "```\r\n",
            "## 仍在围栏\n",
            "`````  \n",
            " # 价格#\n",
            "~~~\n",
            "# 波浪围栏\n",
            "~~~\n",
            "####### 过多\n",
            "###无分隔\n",
            "###### \t",
        );
        assert_eq!(
            transform_text(query).as_deref(),
            Ok("行号,级别,标题\r\n1,2,\"茶,咖啡\"\r\n8,1,价格#\r\n14,6,\"\"")
        );
        assert_eq!(
            transform_text("markdown-headings-csv 正文").as_deref(),
            Ok("行号,级别,标题")
        );
    }

    #[test]
    fn escapes_commonmark_punctuation_and_restores_only_ascii_escapes() {
        assert_eq!(
            transform_text("Markdown转义 *茶* [咖啡]").as_deref(),
            Ok(r"\*茶\* \[咖啡\]")
        );
        assert_eq!(
            transform_text(r"Markdown还原 \*茶\* \[咖啡\]").as_deref(),
            Ok("*茶* [咖啡]")
        );
        assert_eq!(
            transform_text(r"markdown-unescape \q \中 \? \\!").as_deref(),
            Ok(r"\q \中 ? \!")
        );
        let punctuation: String = (b' '..=b'~')
            .filter(u8::is_ascii_punctuation)
            .map(char::from)
            .collect();
        let source = format!("茶 {punctuation}\n咖啡");
        assert_eq!(unescape_markdown(&escape_markdown(&source)), source);
        assert_eq!(unescape_markdown("\\\n"), "\\\n");
    }

    #[test]
    fn escapes_html_characters_and_decodes_supported_references_once() {
        for (query, expected) in [
            (
                r#"HTML转义 <b title="甲">茶 & '咖啡'</b>"#,
                "&lt;b title=&quot;甲&quot;&gt;茶 &amp; &#39;咖啡&#39;&lt;/b&gt;",
            ),
            (
                "HTML还原 &lt;b&gt;茶 &amp; 咖啡&#X1F600;&lt;/b&gt;",
                "<b>茶 & 咖啡😀</b>",
            ),
            (
                "html-unescape &AMP;&apos;&nbsp;&#128;&#xD800;&#0;&#999999999999;",
                "&'\u{a0}€���",
            ),
            (
                "HTML还原 &amp;lt; &unknown; &#x; &#-1; &lt&GT;",
                "&lt; &unknown; &#x; &#-1; &lt>",
            ),
            ("html-escape “ A & B ”", " A &amp; B "),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
    }

    #[test]
    fn converts_unicode_code_points_without_combining_or_losing_scalars() {
        for (query, expected) in [
            ("码位 你👩‍💻", "U+4F60 U+1F469 U+200D U+1F4BB"),
            ("码位 “ e\u{301} ”", "U+0020 U+0065 U+0301 U+0020"),
            ("码位解码 u+4f60 U+1F469\nU+200D U+1F4BB", "你👩‍💻"),
            ("codepoints-decode U+000A U+9", "\n\t"),
            ("codepoints \"\"", ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        for code in ["U+", "U++0041", "U+D800", "U+110000", "U+0000041", "0041"] {
            assert_eq!(
                transform_text(&format!("码位解码 {code}")),
                Err(TextError::InvalidCodePoint),
                "{code}"
            );
        }
        assert_eq!(
            transform_text("码位解码 U+0061 U+0000"),
            Err(TextError::NullCharacter)
        );
    }

    #[test]
    fn removes_latin_accents_without_changing_other_scripts_or_presentation_selectors() {
        for (query, expected) in [
            ("拉丁去重音 Café déjà vu İstanbul", "Cafe deja vu Istanbul"),
            ("拉丁去重音 Cafe\u{301}, Viê\u{323}t Nam", "Cafe, Viet Nam"),
            ("拉丁去重音 Γειά مُ 한 北京 👩‍💻 ✈️", "Γειά مُ 한 北京 👩‍💻 ✈️"),
            (
                "strip-latin-accents A\u{fe0e} café Łódź Æ Ａ",
                "A\u{fe0e} cafe Łodz Æ Ａ",
            ),
            ("拉丁去重音 \"  Café\r\nNîmes  \"", "  Cafe\r\nNimes  "),
            ("拉丁去重音 \"\"", ""),
        ] {
            assert_eq!(transform_text(query).unwrap(), expected, "{query}");
        }
    }

    #[test]
    fn normalizes_unicode_in_all_four_standard_forms() {
        for (query, expected) in [
            ("Unicode规范化 NFC \" Cafe\u{301} \"", " Café "),
            ("Unicode规范化 nfd Café", "Cafe\u{301}"),
            ("unicode-normalize NFKC ＡＢＣ①", "ABC1"),
            ("unicode-normalize NFKD Ａ①é", "A1e\u{301}"),
            ("Unicode规范化 NFC ①", "①"),
            ("Unicode规范化 NFC \"\"", ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        assert_eq!(
            transform_text("Unicode规范化 UTF8 Café"),
            Err(TextError::UnicodeNormalizationArguments),
        );
    }

    #[test]
    fn tabulates_unicode_scalars_and_their_original_utf8_offsets() {
        assert_eq!(
            transform_text("码位表 \"北\u{200b}😀\"").as_deref(),
            Ok(concat!(
                "序号,字节位置,字符,码位,UTF-8,UTF-16\r\n",
                "1,1,北,U+5317,E5 8C 97,5317\r\n",
                "2,4,\\u{200b},U+200B,E2 80 8B,200B\r\n",
                "3,7,😀,U+1F600,F0 9F 98 80,D83D DE00",
            )),
        );
        assert_eq!(
            transform_text("codepoint-table \" \t,e\u{0301}\"").as_deref(),
            Ok(concat!(
                "序号,字节位置,字符,码位,UTF-8,UTF-16\r\n",
                "1,1,␠,U+0020,20,0020\r\n",
                "2,2,␉,U+0009,09,0009\r\n",
                "3,3,\",\",U+002C,2C,002C\r\n",
                "4,4,e,U+0065,65,0065\r\n",
                "5,5,\\u{301},U+0301,CC 81,0301",
            )),
        );
        assert_eq!(
            transform_text("码位表 \"\"").as_deref(),
            Ok("序号,字节位置,字符,码位,UTF-8,UTF-16"),
        );
    }

    #[test]
    fn distinguishes_grapheme_scalar_utf16_and_utf8_lengths() {
        assert_eq!(
            transform_text("长度详情 \"👩‍💻 e\u{0301}\"").as_deref(),
            Ok("3 字素簇 · 6 Unicode 码位\n8 UTF-16 单元 · 15 UTF-8 字节")
        );
        assert_eq!(
            transform_text("length-details \"\r\n\"").as_deref(),
            Ok("1 字素簇 · 2 Unicode 码位\n2 UTF-16 单元 · 2 UTF-8 字节")
        );
        assert_eq!(
            transform_text("长度详情 \"\"").as_deref(),
            Ok("0 字素簇 · 0 Unicode 码位\n0 UTF-16 单元 · 0 UTF-8 字节")
        );
    }

    #[test]
    fn lists_unicode_word_counts_in_stable_frequency_order() {
        assert_eq!(
            transform_text("词频 tea, coffee. tea Tea").as_deref(),
            Ok("词语,次数\r\ntea,2\r\ncoffee,1\r\nTea,1")
        );
        assert_eq!(
            transform_text("word-frequency e\u{0301} e\u{0301} CAFÉ").as_deref(),
            Ok("词语,次数\r\ne\u{0301},2\r\nCAFÉ,1")
        );
        assert_eq!(
            transform_text("词频 ... -- !!!").as_deref(),
            Ok("词语,次数")
        );
    }

    #[test]
    fn reports_frequencies_of_complete_non_whitespace_graphemes_as_csv() {
        assert_eq!(
            transform_text("字频 \"茶👩‍💻茶👩‍💻,e\u{0301}　a\"").as_deref(),
            Ok("字符,次数\r\n茶,2\r\n👩‍💻,2\r\n\",\",1\r\ne\u{0301},1\r\na,1")
        );
        assert_eq!(transform_text("字频 \" \t \"").as_deref(), Ok("字符,次数"));
    }

    #[test]
    fn counts_graphemes_and_utf8_bytes_including_quoted_spaces() {
        for (input, expected) in [
            ("你好👩‍💻", "3 字符 · 17 UTF-8 字节"),
            ("e\u{301}", "1 字符 · 3 UTF-8 字节"),
            ("\" a \"", "3 字符 · 3 UTF-8 字节"),
            ("“ 你 ”", "3 字符 · 5 UTF-8 字节"),
            ("\"\"", "0 字符 · 0 UTF-8 字节"),
        ] {
            assert_eq!(count_text(input).as_deref(), Ok(expected), "{input}");
        }
        assert_eq!(count_text(""), Err(TextError::MissingText));
        assert_eq!(count_text("“你好"), Err(TextError::UnclosedQuote));
    }

    #[test]
    fn replaces_literal_text_with_quoted_operands_and_reverses_graphemes() {
        for (input, expected) in [
            (r#"替换 "A B" "X" A B | A B"#, "X | X"),
            (r#"replace "," "\n" a,b,c"#, "a\nb\nc"),
            (r#"替换 "." "" a.b.c"#, "abc"),
            ("替换 “甲” “乙” “ 甲 甲 ”", " 乙 乙 "),
            ("倒序 A👩‍💻中", "中👩‍💻A"),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected), "{input}");
        }
        for (input, expected) in [
            (r#"替换 "a""b" a"#, TextError::InvalidReplacementArguments),
            (r#"替换 "a" "#, TextError::IncompleteReplacement),
            (r#"替换 "" "x" a"#, TextError::EmptySearchText),
            (r#"替换 "a" "\u0000" a"#, TextError::NullCharacter),
        ] {
            assert_eq!(transform_text(input), Err(expected), "{input}");
        }
        let large = format!(r#"替换 "x" "{}" {}"#, "Y".repeat(1500), "x".repeat(1500));
        assert_eq!(transform_text(&large), Err(TextError::ResultTooLarge));
    }

    #[test]
    fn groups_lines_into_fixed_width_csv_records_and_pads_the_final_record() {
        for (query, expected) in [
            ("按行分组CSV 3 甲\n乙\n丙\n丁", "甲,乙,丙\r\n丁,\"\",\"\""),
            (
                "chunk-lines-csv 2 a,b\r\n\r\n\"c\"",
                "\"a,b\",\"\"\r\n\"\"\"c\"\"\",\"\"",
            ),
            ("按行分组CSV 1 甲\r\n乙\n", "甲\r\n乙"),
            ("按行分组CSV 2 \"\"", ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        for width in ["0", "129", "2.5"] {
            assert_eq!(
                transform_text(&format!("按行分组CSV {width} 甲")),
                Err(TextError::CsvColumnCount)
            );
        }
    }

    #[test]
    fn splits_paragraphs_on_blank_lines_and_keeps_original_positions_and_breaks() {
        let (_, query) = super::super::scope::scoped_query(
            "文本: 空行分段CSV\r\n\r\n 甲\r\n乙\t\u{2028}\t \r第三\n四\u{2029}\u{2029}",
        )
        .unwrap();
        let expected = "段号,起始行,结束行,原文\r\n1,2,3,\" 甲\r\n乙\t\"\r\n2,5,6,\"第三\n四\"";
        assert_eq!(transform_text(query).as_deref(), Ok(expected));
        assert_eq!(text_csv_report(query).unwrap().as_deref(), Ok(expected));
        assert_eq!(
            transform_text("paragraphs-csv \r\n \r\n\t").as_deref(),
            Ok("段号,起始行,结束行,原文"),
        );
    }

    #[test]
    fn locates_unusual_whitespace_by_unicode_column() {
        let (_, query) = super::super::scope::scoped_query(
            "文本: 特殊空白CSV\r\n甲\u{a0}乙\t \r\n e\u{301}\u{202f}丁\u{2028}\u{3000}",
        )
        .unwrap();
        let expected = "行号,列号,空白码位\r\n1,2,U+00A0\r\n2,4,U+202F\r\n3,1,U+3000";
        assert_eq!(transform_text(query).as_deref(), Ok(expected));
        assert_eq!(text_csv_report(query).unwrap().as_deref(), Ok(expected));
        assert_eq!(
            transform_text("unusual-whitespace-csv A\tB \r\nC").as_deref(),
            Ok("行号,列号,空白码位"),
        );
    }

    #[test]
    fn locates_default_ignorable_code_points_including_emoji_controls() {
        let (_, query) = super::super::scope::scoped_query(
            "文本: 默认忽略字符CSV\r\n前\u{200b}👩\u{200d}💻\r\ne\u{301}\u{202e}例\u{ad}\u{a0}\u{2028}☕\u{fe0f}",
        )
        .unwrap();
        let expected = concat!(
            "行号,列号,默认忽略码位",
            "\r\n1,2,U+200B\r\n1,4,U+200D",
            "\r\n2,3,U+202E\r\n2,5,U+00AD\r\n3,2,U+FE0F",
        );
        assert_eq!(transform_text(query).as_deref(), Ok(expected));
        assert_eq!(text_csv_report(query).unwrap().as_deref(), Ok(expected));
        assert_eq!(
            transform_text("default-ignorable-csv e\u{301}\u{a0} \t").as_deref(),
            Ok("行号,列号,默认忽略码位"),
        );
    }

    #[test]
    fn reports_only_lines_with_trailing_whitespace_at_the_original_columns() {
        let (_, query) = super::super::scope::scoped_query(
            "文本: 行尾空白CSV\r\n  A\t \r\nB\r中\u{3000}\t\u{2028}\t\u{2029}\u{301}尾 ",
        )
        .unwrap();
        assert_eq!(
            transform_text(query).as_deref(),
            Ok(concat!(
                "行号,起始列,空白码位数,空白字符",
                "\r\n1,4,2,␉␠",
                "\r\n3,2,2,<U+3000>␉",
                "\r\n4,1,1,␉",
                "\r\n5,3,1,␠",
            ))
        );
        assert_eq!(
            transform_text("trailing-whitespace-csv ABC\r\nDEF").as_deref(),
            Ok("行号,起始列,空白码位数,空白字符")
        );
    }

    #[test]
    fn counts_each_line_with_exact_whitespace_and_mixed_line_endings() {
        let query = "行长度CSV\r\nÁ😀\r\n\r北 \t";
        let expected =
            "行号,字素簇,码位,UTF-16单元,UTF-8字节\r\n1,2,3,4,7\r\n2,0,0,0,0\r\n3,3,3,3,5";
        assert_eq!(transform_text(query).as_deref(), Ok(expected));
        assert_eq!(text_csv_report(query).unwrap().as_deref(), Ok(expected));
        assert_eq!(
            transform_text("LINE-LENGTHS-CSV  \n\t\n").as_deref(),
            Ok("行号,字素簇,码位,UTF-16单元,UTF-8字节\r\n1,1,1,1,1\r\n2,1,1,1,1"),
        );
        assert_eq!(transform_text("行长度CSV "), Err(TextError::MissingText));
    }

    #[test]
    fn splits_fixed_width_text_at_grapheme_boundaries_and_keeps_remaining_content() {
        let query = "定宽转CSV [2,1]\r\nÁ👩‍💻中,余 \r\nx\r\n\r\n\"y北尾 ";
        let expected =
            "列1,列2,余下\r\nÁ👩‍💻,中,\",余 \"\r\nx,\"\",\"\"\r\n\"\",\"\",\"\"\r\n\"\"\"y\",北,尾 ";
        assert_eq!(transform_text(query).as_deref(), Ok(expected));
        assert_eq!(text_csv_report(query).unwrap().as_deref(), Ok(expected));
        assert_eq!(
            transform_text("FIXED-WIDTH-CSV [1]  前后 ").as_deref(),
            Ok("列1,余下\r\n ,前后 "),
        );
        for widths in ["[]", "[0]", "[4097]", "[1.5]", "[-1]"] {
            assert_eq!(
                transform_text(&format!("定宽转CSV {widths} 示例")),
                Err(TextError::FixedWidthColumns),
            );
        }
    }

    #[test]
    fn locates_the_first_text_difference_even_when_it_is_invisible() {
        const HEADER: &str = "码位位置,字节位置,原码位,原字符,新码位,新字符";
        for (query, row) in [
            (
                r#"首处差异CSV "茶😀\u00a0叶" "茶😀 叶""#,
                "3,8,U+00A0,<U+00A0>,U+0020,␠",
            ),
            (r#"首处差异CSV "A\r\nB" "A\nB""#, "2,2,U+000D,␍,U+000A,␊"),
            (
                r#"first-difference-csv "茶" "茶叶""#,
                "2,4,\"\",末尾,U+53F6,叶",
            ),
            (r#"首处差异CSV "茶叶" "茶""#, "2,4,U+53F6,叶,\"\",末尾"),
        ] {
            assert_eq!(
                transform_text(query).as_deref(),
                Ok(format!("{HEADER}\r\n{row}").as_str()),
                "{query}",
            );
        }
        assert_eq!(
            transform_text(r#"首处差异CSV "茶" "茶""#).as_deref(),
            Ok(HEADER)
        );
    }

    #[test]
    fn pairs_multiple_text_lists_as_csv_with_short_and_empty_columns() {
        assert_eq!(
            transform_text(r#"逐行配对 ["苹果\n梨\n茶","3\n2","\"箱\"",""]"#).as_deref(),
            Ok("苹果,3,\"\"\"箱\"\"\",\"\"\r\n梨,2,\"\",\"\"\r\n茶,\"\",\"\",\"\"")
        );
        assert_eq!(
            transform_text(r#"zip-lines ["\n甲",""]"#).as_deref(),
            Ok("\"\",\"\"\r\n甲,\"\"")
        );
        for input in [
            r#"逐行配对 []"#,
            r#"逐行配对 ["甲"]"#,
            r#"逐行配对 ["甲",null]"#,
        ] {
            assert_eq!(transform_text(input), Err(TextError::CsvTextColumns));
        }
        assert_eq!(
            transform_text(r#"逐行配对 ["甲","\u0000"]"#),
            Err(TextError::NullCharacter)
        );
    }

    #[test]
    fn pairs_text_lines_as_csv_with_empty_cells_and_escaped_quotes() {
        assert_eq!(
            transform_text(r#"逐行配对 "a,b\n\"quote\"" "甲\r\n乙\r\n丙""#).as_deref(),
            Ok("\"a,b\",甲\r\n\"\"\"quote\"\"\",乙\r\n\"\",丙")
        );
        assert_eq!(
            transform_text(r#"zip-lines "A\n\nB" "1\n2""#).as_deref(),
            Ok("A,1\r\n\"\",2\r\nB,\"\"")
        );
        assert_eq!(transform_text(r#"逐行配对 "" """#).as_deref(), Ok(""));
        assert_eq!(
            transform_text(r#"逐行配对 "A" "B" "C""#),
            Err(TextError::InvalidLineComparison)
        );
        let long = "a".repeat(MAX_EXPANDED_TEXT_BYTES / 2);
        assert_eq!(
            transform_text(&format!("逐行配对 \"{long}\" \"{long}\"")),
            Err(TextError::ResultTooLarge)
        );
    }

    #[test]
    fn joins_and_splits_lines_with_literal_quoted_delimiters() {
        for (query, expected) in [
            ("按行拼接 \", \" 苹果\r\n梨", "苹果, 梨"),
            ("按行拼接 “” 甲\n乙", "甲乙"),
            ("join-lines \"\\t\" \" 甲\n\n乙 \"", " 甲\t\t乙 "),
            ("拆分成行 “、” 苹果、梨", "苹果\n梨"),
            ("split-lines \"::\" ::A::::B::", "\nA\n\nB\n"),
            ("拆分成行 \",\" \"\"", ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        for (query, error) in [
            (r#"拆分成行 "" A"#, TextError::EmptyDelimiter),
            (r#"拆分成行 ",""#, TextError::IncompleteTextArgument),
            (r#"按行拼接 ","A"#, TextError::InvalidTextArgument),
            (r#"按行拼接 "\u0000" A"#, TextError::NullCharacter),
        ] {
            assert_eq!(transform_text(query), Err(error), "{query}");
        }
        let large = format!(r#"按行拼接 "{}" {}"#, ",".repeat(1500), "x\n".repeat(1000));
        assert_eq!(transform_text(&large), Err(TextError::ResultTooLarge));
    }

    #[test]
    fn includes_or_excludes_literal_matching_lines_in_input_order() {
        for (query, expected) in [
            ("保留行 \"错误\" 成功\r\n错误 A\n错误 B", "错误 A\n错误 B"),
            ("排除行 “错误” 成功 A\r\n错误 B\n成功 C", "成功 A\n成功 C"),
            ("keep-lines \"b.\" beta\nb.\nB.", "b."),
            ("exclude-lines \"x\" \" 甲\nx\n乙 \"", " 甲\n乙 "),
            ("keep-lines \"x\" abc", ""),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
        assert_eq!(
            transform_text(r#"保留行 "" 内容"#),
            Err(TextError::EmptySearchText)
        );
    }

    #[test]
    fn picks_original_result_lines_across_unicode_and_mixed_newlines() {
        let source = " 甲 \r\n乙\u{2028}\r丁\n";
        assert_eq!(
            pick_original_result_lines("1,3-4", source).as_deref(),
            Ok(" 甲 \n\n丁")
        );
        assert_eq!(pick_original_result_lines("5", source).as_deref(), Ok(""));
        assert_eq!(
            pick_original_result_lines("6", source),
            Err(TextError::MissingLine)
        );
    }

    #[test]
    fn searches_for_any_text_keyword_with_the_same_original_line_numbering() {
        let input = "\"warn 错误\" ok\r\nＷＡＲＮ 网关\r恢复\u{2028}错误,重试";
        assert_eq!(
            transform_text(&format!("搜索任一 {input}")).as_deref(),
            Ok("ＷＡＲＮ 网关\n错误,重试")
        );
        assert_eq!(
            transform_text(&format!("搜索任一CSV {input}")).as_deref(),
            Ok("原行号,原文\r\n2,ＷＡＲＮ 网关\r\n4,\"错误,重试\"")
        );
        assert_eq!(
            transform_text("search-any-lines \"\" 甲\r\n乙").as_deref(),
            Ok("甲\r\n乙")
        );
    }

    #[test]
    fn reports_selected_original_line_numbers_in_source_order() {
        let query = "取行CSV 3-4,1,3 \"一\r\n二\u{2028}三,详情\n\"";
        let expected = "原行号,原文\r\n1,一\r\n3,\"三,详情\"\r\n4,\"\"";
        assert_eq!(text_csv_report(query).unwrap().as_deref(), Ok(expected));
        assert_eq!(transform_text(query).as_deref(), Ok(expected));
        assert_eq!(
            transform_text("取行CSV 3 一\n二"),
            Err(TextError::MissingLine)
        );
    }

    #[test]
    fn reports_original_positions_of_matching_text_lines() {
        let query = "搜索行CSV \"north 茶\" 茶 SOUTH\r\n ＮＯＲＴＨ 茶,甲 \u{2028}\rNorth 茶乙";
        let expected = "原行号,原文\r\n2,\" ＮＯＲＴＨ 茶,甲 \"\r\n4,North 茶乙";
        assert_eq!(transform_text(query).as_deref(), Ok(expected));
        assert_eq!(text_csv_report(query).unwrap().as_deref(), Ok(expected));
        let source = "茶 SOUTH\r\n ＮＯＲＴＨ 茶,甲 \u{2028}\rNorth 茶乙";
        assert_eq!(
            search_result_text_csv(r#""north 茶""#, source, TextWordMatch::All).as_deref(),
            Ok(expected)
        );
        assert_eq!(
            transform_text("search-lines-csv \"茶\" north").as_deref(),
            Ok("原行号,原文")
        );
    }

    #[test]
    fn reports_regex_filtered_lines_with_original_numbers_and_quoted_text() {
        let source = "ok\r\nWARN,网关\u{2028}warn\rWARN 重试";
        let keep = format!("正则保留行CSV \"^WARN\" {source}");
        let exclude = format!("正则排除行CSV \"^WARN\" {source}");
        let expected = "原行号,原文\r\n2,\"WARN,网关\"\r\n4,WARN 重试";
        assert_eq!(text_csv_report(&keep).unwrap().as_deref(), Ok(expected));
        assert_eq!(transform_text(&keep).as_deref(), Ok(expected));
        assert_eq!(
            transform_text(&exclude).as_deref(),
            Ok("原行号,原文\r\n1,ok\r\n3,warn")
        );
        assert_eq!(
            transform_text(&format!("正则保留行 \"^WARN\" {source}")).as_deref(),
            Ok("WARN,网关\nWARN 重试")
        );
        assert_eq!(
            transform_text(&format!("正则排除行 \"^WARN\" {source}")).as_deref(),
            Ok("ok\nwarn")
        );
        assert_eq!(
            transform_text("正则保留行CSV \"^WARN\" 恢复").as_deref(),
            Ok("原行号,原文")
        );
    }

    #[test]
    fn searches_attached_original_lines_with_one_regex_and_reports_match_offset() {
        let source = "ok\r\n前缀 WARN,网关\u{2028}warn\rWARN 重试";
        let arguments = r#""WARN""#;
        assert_eq!(
            search_result_regex_lines(arguments, source, false).as_deref(),
            Ok("前缀 WARN,网关\nWARN 重试")
        );
        assert_eq!(
            search_result_regex_lines(arguments, source, true).as_deref(),
            Ok("原行号,原文\r\n2,\"前缀 WARN,网关\"\r\n4,WARN 重试")
        );
        assert_eq!(
            first_result_regex_byte(arguments, "前缀 WARN,网关"),
            Some("前缀 ".len())
        );
        assert_eq!(first_result_regex_byte(arguments, "warn"), None);
        assert_eq!(
            search_result_regex_lines(r#""[""#, source, true),
            Err(TextError::InvalidRegex)
        );
    }

    #[test]
    fn summarizes_keyword_match_modes_over_original_text_lines() {
        let input =
            "关键词统计CSV \"warn 错误\" \"恢复\r\nＷＡＲＮ 网关\u{2028}错误\nWARN 错误\r\"";
        let expected = "条件,行数\r\n全部行,4\r\n匹配全部词,1\r\n匹配任一词,3\r\n无关键词,1";
        assert_eq!(text_csv_report(input).unwrap().as_deref(), Ok(expected));
        assert_eq!(transform_text(input).as_deref(), Ok(expected));
        assert_eq!(
            transform_text("关键词统计CSV \"　\" 恢复"),
            Err(TextError::EmptySearchText)
        );
    }

    #[test]
    fn excludes_lines_containing_any_normalized_keyword() {
        let source = "ok\r\nＷＡＲＮ 网关\u{2028}恢复,完成\r错误,重试";
        let query = r#""warn 错误""#;
        let expected = "原行号,原文\r\n1,ok\r\n3,\"恢复,完成\"";
        assert_eq!(
            transform_text(&format!("排除关键词 {query} {source}")).as_deref(),
            Ok("ok\n恢复,完成")
        );
        assert_eq!(
            transform_text(&format!("排除关键词CSV {query} {source}")).as_deref(),
            Ok(expected)
        );
        assert_eq!(
            search_result_text_csv(query, source, TextWordMatch::Exclude).as_deref(),
            Ok(expected)
        );
        assert_eq!(
            search_result_text(r#""""#, source, TextWordMatch::Exclude).as_deref(),
            Ok(source)
        );
    }

    #[test]
    fn filters_a_text_result_with_keywords_separate_from_its_lines() {
        let source = " 北: ＯＫ\r\n南: \"tea\"\u{2028}西: OFF \r";
        assert_eq!(
            search_result_text(r#""""#, source, TextWordMatch::All).as_deref(),
            Ok(source)
        );
        assert_eq!(
            search_result_text("“北 ok”", source, TextWordMatch::All).as_deref(),
            Ok(" 北: ＯＫ")
        );
        assert_eq!(
            search_result_text(r#""南" 其他文本"#, source, TextWordMatch::All),
            Err(TextError::InvalidTextArgument)
        );
    }

    #[test]
    fn finds_the_first_keyword_byte_in_original_unicode_text() {
        let line = "Ａİ😀　ＷＡＲＮ 网关错误";
        let arguments = r#""错误 warn" "内嵌原文""#;
        assert_eq!(
            first_result_keyword_byte(arguments, line),
            Some("Ａİ😀　".len())
        );
        assert_eq!(
            first_result_keyword_byte(r#""错误""#, line),
            line.find("错误")
        );
        assert_eq!(first_result_keyword_byte(r#""""#, line), None);
        assert_eq!(first_result_keyword_byte(r#""其他""#, line), None);
    }

    #[test]
    fn searches_text_lines_for_all_keywords_and_keeps_the_original_line_text() {
        for (input, expected) in [
            (
                "搜索行 \"ｏｋ 北\" \"  北区: OK \r南区: OK\r\nOK: 北站\n北站待定\"",
                "  北区: OK \nOK: 北站",
            ),
            (
                "search-lines \"ＫＥＹ　Ａ\" A:key\nkey B\nkey A",
                "A:key\nkey A",
            ),
            ("搜索行 \"　 \" \"甲\r\n\r乙\n\"", "甲\r\n\r乙\n"),
            ("搜索行 \"北\" 甲\u{2028}北站\u{2029}丙", "北站"),
            ("搜索行 \"未匹配\" A\nB", ""),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected), "{input}");
        }
    }

    #[test]
    fn exports_context_with_original_line_numbers_and_match_flags() {
        assert_eq!(
            transform_text(
                "匹配上下文CSV [\"错误\",1,1] 起始\r\n请求\r\n错误,重试\r\n\r\n错误结束\r\n恢复\r\n完成",
            )
            .as_deref(),
            Ok("行号,命中,原文\r\n2,0,请求\r\n3,1,\"错误,重试\"\r\n4,0,\"\"\r\n5,1,错误结束\r\n6,0,恢复"),
        );
        assert_eq!(
            transform_text("正则上下文CSV [\"^WARN\",0,1] INFO 开始\nWARN 重试\n恢复").as_deref(),
            Ok("行号,命中,原文\r\n2,1,WARN 重试\r\n3,0,恢复"),
        );
        assert_eq!(
            transform_text("context-lines-csv [\"missing\",1,1] 无结果").as_deref(),
            Ok("行号,命中,原文"),
        );
    }

    #[test]
    fn locates_every_line_of_a_text_difference_block_in_the_input() {
        let term = r#"差异块CSV "头\r\n旧\u0020甲\r\n旧乙\n尾" "头\n新甲\n尾""#;
        let old = text_diff_block_source_range(term, 2, 2, false).unwrap();
        let new = text_diff_block_source_range(term, 2, 1, true).unwrap();
        assert_eq!(&term[old], r"旧\u0020甲\r\n旧乙");
        assert_eq!(&term[new], "新甲");
        assert_eq!(text_diff_block_source_range(term, 2, 0, true), None);
        assert_eq!(text_diff_block_source_range(term, 3, 4, true), None);
        assert_eq!(
            text_diff_block_source_range(term, 2, usize::MAX, true),
            None
        );
    }

    #[test]
    fn maps_compared_lines_to_original_input_including_json_escapes() {
        let term =
            r#"差异上下文CSV [1,0] "标题\r\n旧\u0020\uD83D\uDE00\n尾" "标题\u000a新\\n值\n尾""#;
        for (line, value, right, raw) in [
            (1, "标题", false, "标题"),
            (2, "旧 😀", false, r"旧\u0020\uD83D\uDE00"),
            (2, "新\\n值", true, r"新\\n值"),
            (3, "尾", true, "尾"),
        ] {
            let source = text_diff_line_source_range(term, line, value, right).unwrap();
            assert_eq!(&term[source], raw);
        }
        assert_eq!(text_diff_line_source_range(term, 2, "错字", false), None);
        let literal = "逐行比较CSV “前\r\n旧😀\n后” “前\n新\n后”";
        let range = text_diff_line_source_range(literal, 2, "旧😀", false).unwrap();
        assert_eq!(&literal[range], "旧😀");
        let blank = r#"逐行比较CSV "前\n\n后" "前\n新\n后""#;
        assert_eq!(
            blank.get(text_diff_line_source_range(blank, 2, "", false).unwrap()),
            Some("")
        );
    }

    #[test]
    fn includes_asymmetric_line_context_once_in_original_input_order() {
        for (query, output) in [
            (
                "匹配上下文 [\"错误\",1,1] 启动\r\n错误 A\r\n重试\r\n错误 B\r\n恢复\r\n结束",
                "启动\n错误 A\n重试\n错误 B\n恢复",
            ),
            (
                "regex-context-lines [\"^WARN\",0,1] INFO 启动\nWARN 重试\n\nWARN 结束",
                "WARN 重试\n\nWARN 结束",
            ),
            ("context-lines [\"x\",0,0] x\nX\ny\nlast x", "x\nlast x"),
            ("context-lines [\"missing\",1,1] 无结果", ""),
            ("context-lines [\"x\",8,8]\n\nx\n\\s", "\nx\n\\s"),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(output), "{query}");
        }
        for (query, error) in [
            ("匹配上下文 [\"x\",-1,0] x", TextError::LineContextArguments),
            ("匹配上下文 [\"\",1,1] x", TextError::EmptySearchText),
            ("正则上下文 [\"[\",1,1] x", TextError::InvalidRegex),
        ] {
            assert_eq!(transform_text(query), Err(error), "{query}");
        }
        let entire = format!("context-lines [\"x\",{0},{0}] a\nx\nz", usize::MAX);
        assert_eq!(transform_text(&entire).as_deref(), Ok("a\nx\nz"));
    }

    #[test]
    fn reports_all_duplicate_line_positions_in_source_order() {
        let source = "开头\r\n甲,乙\u{2028}单独\r甲,乙\r\n甲,乙 \n甲,乙\n";
        let input = format!("重复位置CSV {source}");
        let expected = "原行号,次数,原文\r\n2,3,\"甲,乙\"\r\n4,3,\"甲,乙\"\r\n6,3,\"甲,乙\"";
        assert_eq!(text_csv_report(&input).unwrap().as_deref(), Ok(expected));
        assert_eq!(transform_text(&input).as_deref(), Ok(expected));
        assert_eq!(
            transform_text("重复位置CSV A\na").as_deref(),
            Ok("原行号,次数,原文")
        );
        assert_eq!(
            transform_text("重复位置CSV a\n\nb\n\nc").as_deref(),
            Ok("原行号,次数,原文\r\n2,2,\"\"\r\n4,2,\"\"")
        );
    }

    #[test]
    fn reports_global_line_frequencies_and_first_occurrences() {
        let input = "行频数CSV 确认\r\n恢复,完成\u{2028}警告\n恢复,完成\r复查\r\n警告";
        let expected = "次数,首行号,原文\r\n2,2,\"恢复,完成\"\r\n2,3,警告\r\n1,1,确认\r\n1,5,复查";
        assert_eq!(text_csv_report(input).unwrap().as_deref(), Ok(expected));
        assert_eq!(transform_text(input).as_deref(), Ok(expected));
        assert_eq!(
            transform_text("行频数CSV \"A\n\nA\n\nB\n\"").as_deref(),
            Ok("次数,首行号,原文\r\n2,1,A\r\n2,2,\"\"\r\n1,5,B")
        );
    }

    #[test]
    fn counts_adjacent_identical_lines_without_merging_separate_groups() {
        let input = "连续计数CSV \"告警,茶\r\n告警,茶\u{2028}\u{2029}\n告警,茶\r正常\n\"";
        let expected =
            "起始行,次数,原文\r\n1,2,\"告警,茶\"\r\n3,2,\"\"\r\n5,1,\"告警,茶\"\r\n6,1,正常";
        assert_eq!(text_csv_report(input), Some(Ok(expected.to_owned())));
        assert_eq!(
            transform_text("连续计数CSV \"\""),
            Err(TextError::MissingText)
        );
        assert_eq!(
            transform_text("连续计数CSV \"含\0空字符\""),
            Err(TextError::NullCharacter)
        );
    }

    #[test]
    fn exports_custom_line_numbers_and_retains_empty_lines_across_separators() {
        assert_eq!(
            transform_text("编号CSV [100,10] \" 甲,一\r\n\r乙\u{2028}\u{2029}丙\n\"").as_deref(),
            Ok("编号,原文\r\n100,\" 甲,一\"\r\n110,\"\"\r\n120,乙\r\n130,\"\"\r\n140,丙")
        );
        assert_eq!(
            transform_text("number-lines-csv [1,-2] 甲\n乙\n丙").as_deref(),
            Ok("编号,原文\r\n1,甲\r\n-1,乙\r\n-3,丙")
        );
        assert_eq!(
            transform_text("编号CSV [9223372036854775807,1] 甲").as_deref(),
            Ok("编号,原文\r\n9223372036854775807,甲")
        );
        assert_eq!(
            transform_text("编号CSV [9223372036854775807,1] 甲\n乙"),
            Err(TextError::LineNumberOverflow)
        );
        assert_eq!(
            transform_text("编号CSV [100,0.5] 甲"),
            Err(TextError::InvalidLineNumbering)
        );
    }

    #[test]
    fn calculates_both_crc32_variants_over_the_exact_utf8_text() {
        for (query, expected) in [
            ("CRC32 123456789", "cbf43926"),
            ("CRC32C 123456789", "e3069283"),
            ("crc-32 北京", "cc6b7e91"),
            ("crc-32c 北京", "a95fb32f"),
            ("CRC32 \" 空\r\n \"", "9f31c5d0"),
            ("CRC32C \" 空\r\n \"", "a348b23c"),
            ("CRC32 \"\"", "00000000"),
            ("CRC32C \"\"", "00000000"),
        ] {
            assert_eq!(transform_text(query).as_deref(), Ok(expected), "{query}");
        }
    }

    #[test]
    fn hashes_the_exact_utf8_text() {
        for (input, expected) in [
            (
                "SHA-256 北京",
                "68c77e155132565e1cbbace574552fedbb9e769c147d0e9e5ed64701f0cdf82d",
            ),
            (
                "sha512 abc",
                concat!(
                    "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a",
                    "2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
                ),
            ),
            (
                "SHA256 \"\"",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected), "{input}");
        }
    }

    #[test]
    fn changes_unicode_case_and_collapses_whitespace() {
        for (input, expected) in [
            ("大写 Straße", "STRASSE"),
            ("LOWER “ ÉTÉ ”", " été "),
            ("小写 你好ABC", "你好abc"),
            ("合并空白 A　 B\tC", "A B C"),
            ("collapse \"  A   B  \"", "A B"),
        ] {
            assert_eq!(transform_text(input).as_deref(), Ok(expected), "{input}");
        }
        for (input, error) in [
            ("大写", TextError::IncompleteTransform),
            ("小写 “ABC", TextError::UnclosedQuote),
            ("缩写 ABC", TextError::UnknownOperation),
        ] {
            assert_eq!(transform_text(input), Err(error), "{input}");
        }
    }
}
