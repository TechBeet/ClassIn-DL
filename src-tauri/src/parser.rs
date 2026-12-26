//! 从剪贴板文本或 ClassIn JSON 中解析视频链接。
//!
//! 解析策略（按优先级）：
//! 1. **ClassIn 专用快路径**：识别 `getLessonRecordInfo` 响应结构（`data.lessonData.fileList[]`），
//!    应用删除/状态过滤、提取 `FileName`/`lessonName`/`Size` 等精确字段。
//! 2. **通用 JSON 递归**：处理任意形态的课程 JSON（`Playset`/`videos`/`url` 等字段）。
//! 3. **正则兜底**：对非 JSON 或截断文本，先反转义 `\/` 再匹配视频 URL。

use crate::models::VideoItem;
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::LazyLock;
use url::Url;

static URL_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"https?://[^\s"'<>{}\[\]\\]+"#).expect("valid URL regex"));

/// JSON 中表示视频直链的字段名（小写匹配）。
const URL_KEYS: &[&str] = &[
    "url",
    "video",
    "link",
    "src",
    "playurl",
    "videourl",
    "play_url",
    "video_url",
    "downloadurl",
    "download_url",
    "mp4url",
    "m3u8url",
    "playbackurl",
    "streamurl",
    "fileurl",
    "resourceurl",
    "mediaurl",
    "cdnurl",
];
/// 包含视频数组的容器字段名（小写匹配）。
const URL_CONTAINER_KEYS: &[&str] = &[
    "playset",
    "videos",
    "urls",
    "videolist",
    "video_list",
    "playlist",
    "filelist",
];
const NAME_KEYS: &[&str] = &["filename", "file_name", "name", "title"];
const LESSON_KEYS: &[&str] = &[
    "lessonname",
    "lesson_name",
    "coursename",
    "course_name",
    "lesson_title",
];

#[derive(Clone, Default)]
struct JsonContext {
    lesson: Option<String>,
    item: Option<String>,
}

#[derive(Default)]
struct Collector {
    seen: HashSet<String>,
    videos: Vec<VideoItem>,
}

impl Collector {
    fn push_with_context(&mut self, url: &str, ctx: &JsonContext) {
        if !self.seen.insert(url.to_string()) {
            return;
        }
        let index = self.videos.len() as u32 + 1;
        let name = pick_name(ctx, url, index);
        self.videos
            .push(VideoItem::new(index, name, url.to_string()));
    }

    fn push_url(&mut self, url: &str) {
        self.push_with_context(url, &JsonContext::default());
    }
}

fn pick_name(ctx: &JsonContext, url: &str, index: u32) -> String {
    if let Some(item) = ctx.item.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return item.to_string();
    }
    if let Some(lesson) = ctx
        .lesson
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return format!("{lesson}_{index}");
    }
    format_url_name(url, index)
}

/// 解析剪贴板内容中的视频列表（保持出现顺序并去重）。
pub fn parse_videos(content: &str) -> Vec<VideoItem> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    // 尝试结构化 JSON 解析
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            // 1. ClassIn 专用快路径
            if let Some(videos) = extract_classin_lessons(&value) {
                if !videos.is_empty() {
                    return videos;
                }
                // 找到了 ClassIn 结构但全部被过滤（已删除/错误），不再走通用路径
                return Vec::new();
            }

            // 2. 通用 JSON 递归
            let mut collector = Collector::default();
            collect_from_json(&value, &JsonContext::default(), &mut collector);
            if !collector.videos.is_empty() {
                return collector.videos;
            }
        }
    }

    // 3. 正则兜底：对非 JSON / 截断文本，先反转义 \/ 使 URL 可匹配
    let cleaned = cleaned_for_regex(trimmed);
    let mut collector = Collector::default();
    for m in URL_REGEX.find_iter(&cleaned) {
        let url = trim_url_punctuation(m.as_str());
        if is_video_url(url) {
            collector.push_url(url);
        }
    }
    collector.videos
}

/// 反转义 JSON 文本中的 `\/` 为 `/`，使正则能提取被转义的 URL。
fn cleaned_for_regex(text: &str) -> String {
    text.replace("\\/", "/")
}

// ---------------------------------------------------------------------------
// ClassIn 专用快路径
// ---------------------------------------------------------------------------

/// 尝试从 ClassIn `getLessonRecordInfo` 响应中提取视频列表。
///
/// 返回 `Some(videos)` 表示识别到了 ClassIn 结构（即使为空——意味着全部被过滤）；
/// 返回 `None` 表示这不是 ClassIn 课程结构，应走通用路径。
fn extract_classin_lessons(root: &Value) -> Option<Vec<VideoItem>> {
    // 检查错误响应：errno != 1 时无有效视频
    if let Some(errno) = root
        .get("error_info")
        .and_then(|e| e.get("errno"))
        .and_then(|v| v.as_i64())
    {
        if errno != 1 {
            return Some(Vec::new());
        }
    }

    // 必须明确是 ClassIn 结构才走快路径：需要有 lessonData / lessonName / error_info 任一标记
    if !is_classin_structure(root) {
        return None;
    }

    let mut out: Vec<VideoItem> = Vec::new();
    let mut found = false;
    extract_classin_recursive(root, &None, &mut out, &mut found);
    if found {
        Some(out)
    } else {
        None
    }
}

/// 判断 JSON 是否为 ClassIn 课程响应结构（含 lessonData / lessonName / error_info 标记）。
fn is_classin_structure(value: &Value) -> bool {
    match value {
        Value::Object(map) => {
            map.contains_key("lessonData")
                || map.contains_key("lessonName")
                || map.contains_key("error_info")
                || map.contains_key("courseName")
        }
        Value::Array(arr) => arr.iter().any(is_classin_structure),
        _ => false,
    }
}

fn extract_classin_recursive(
    value: &Value,
    lesson_ctx: &Option<String>,
    out: &mut Vec<VideoItem>,
    found: &mut bool,
) {
    match value {
        Value::Object(map) => {
            // 继承或更新课程标题上下文。
            // 按 LESSON_KEYS 优先级取第一个非空匹配键，避免 courseName 覆盖 lessonName。
            let mut ctx = lesson_ctx.clone();
            for key in LESSON_KEYS {
                let lower = key.to_ascii_lowercase();
                let matched = map
                    .iter()
                    .find(|(k, _)| k.to_ascii_lowercase() == lower)
                    .and_then(|(_, v)| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                if let Some(name) = matched {
                    ctx = Some(name);
                    break; // 优先级最高的键，不继续查找更低优先级的键
                }
            }

            // 检查是否包含 fileList 容器
            if let Some(file_list) = map.get("fileList").and_then(|v| v.as_array()) {
                if looks_like_classin_filelist(file_list) {
                    *found = true;
                    collect_classin_filelist(file_list, &ctx, out);
                    // fileList 是叶子节点，不再递归其内部
                    return;
                }
            }

            // 递归子节点
            for (_k, v) in map {
                extract_classin_recursive(v, &ctx, out, found);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                extract_classin_recursive(v, lesson_ctx, out, found);
            }
        }
        _ => {}
    }
}

/// 判断数组是否为 ClassIn 的 fileList（包含带 Playset/FileId/Duration 的对象）。
fn looks_like_classin_filelist(file_list: &[Value]) -> bool {
    file_list.iter().any(|item| {
        item.get("Playset").is_some()
            || item.get("FileId").is_some()
            || item.get("Duration").is_some()
    })
}

/// 从 ClassIn fileList 中收集视频，应用删除/状态过滤。
fn collect_classin_filelist(
    file_list: &[Value],
    lesson_name: &Option<String>,
    out: &mut Vec<VideoItem>,
) {
    let mut idx = out.len() as u32 + 1;

    for file in file_list {
        // 过滤：有 DeleteTime 字段 = 已删除
        if file.get("DeleteTime").is_some() {
            continue;
        }
        // 过滤：Status = "100" 或 100 = 已删除/无效
        let status_str = file.get("Status").and_then(|v| v.as_str());
        let status_num = file.get("Status").and_then(|v| v.as_i64());
        if status_str == Some("100") || status_num == Some(100) {
            continue;
        }

        // 提取 Playset 中的所有 URL（可能有多个清晰度版本）
        let playset = match file.get("Playset").and_then(|v| v.as_array()) {
            Some(p) if !p.is_empty() => p,
            _ => continue,
        };

        let urls: Vec<String> = playset
            .iter()
            .filter_map(|p| {
                p.get("Url")
                    .or_else(|| p.get("url"))
                    .or_else(|| p.get("URL"))
            })
            .filter_map(|u| u.as_str())
            .map(normalize_url)
            .filter(|s| is_http_url(s))
            .collect();

        if urls.is_empty() {
            continue;
        }

        // 提取文件名
        let file_name = file
            .get("FileName")
            .or_else(|| file.get("fileName"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        // 预填充文件大小
        let size = parse_size(file.get("Size").or_else(|| file.get("size")));

        // 每个 URL 生成一个 VideoItem；多 URL 时附加清晰度区分
        for (i, url) in urls.iter().enumerate() {
            let name = if !file_name.is_empty() {
                if urls.len() > 1 {
                    format!("{file_name} ({i})")
                } else {
                    file_name.clone()
                }
            } else if let Some(lesson) = lesson_name {
                format!("{lesson}_{idx}")
            } else {
                format!("Video_{idx}")
            };

            let mut item = VideoItem::new(idx, name, url.to_string());
            item.file_size = size;
            out.push(item);
            idx += 1;
        }
    }
}

/// 解析 Size 字段（可能是字符串或数字）。
fn parse_size(v: Option<&Value>) -> u64 {
    let v = match v {
        Some(v) => v,
        None => return 0,
    };
    v.as_str()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .or_else(|| v.as_i64().map(|n| n as u64))
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// 通用 JSON 递归（非 ClassIn 结构的兜底）
// ---------------------------------------------------------------------------

fn collect_from_json(value: &Value, ctx: &JsonContext, collector: &mut Collector) {
    match value {
        Value::Object(map) => {
            let mut local = ctx.clone();
            if let Some(lesson) = get_str_ci(map, LESSON_KEYS) {
                local.lesson = Some(lesson.to_string());
            }
            if let Some(item) = get_str_ci(map, NAME_KEYS) {
                local.item = Some(item.to_string());
            }

            // 1. 当前对象上的 URL 字段
            for (key, val) in map {
                let key_lower = key.to_ascii_lowercase();
                if URL_KEYS.contains(&key_lower.as_str()) {
                    if let Some(s) = val.as_str() {
                        let s = normalize_url(s);
                        if is_http_url(&s) {
                            collector.push_with_context(&s, &local);
                        }
                    }
                }
            }

            // 2. 递归遍历子结构；URL 容器数组允许直接包含字符串链接
            for (key, val) in map {
                let key_lower = key.to_ascii_lowercase();
                let is_container = URL_CONTAINER_KEYS.contains(&key_lower.as_str());
                match val {
                    Value::Array(items) if is_container => {
                        for item in items {
                            match item {
                                Value::String(s) => {
                                    let s = normalize_url(s);
                                    if is_http_url(&s) {
                                        collector.push_with_context(&s, &local);
                                    }
                                }
                                other => collect_from_json(other, &local, collector),
                            }
                        }
                    }
                    Value::Array(items) => {
                        for item in items {
                            collect_from_json(item, &local, collector);
                        }
                    }
                    Value::Object(_) => collect_from_json(val, &local, collector),
                    _ => {}
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::String(s) => {
                        let s = normalize_url(s);
                        if is_video_url(&s) {
                            collector.push_with_context(&s, ctx);
                        }
                    }
                    other => collect_from_json(other, ctx, collector),
                }
            }
        }
        _ => {}
    }
}

fn get_str_ci<'a>(map: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    for (key, val) in map {
        let lower = key.to_ascii_lowercase();
        if keys.contains(&lower.as_str()) {
            if let Some(s) = val.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed);
                }
            }
        }
    }
    None
}

/// 去除链接末尾的标点（如 Markdown 中的 `)`、句号等）。
fn trim_url_punctuation(url: &str) -> &str {
    url.trim_end_matches(['.', ',', ';', ':', '!', ')', ']', '}', '"', '\''])
}

/// 规范化 URL 字符串：清理抓包工具 / 二次转义残留的反斜杠。
///
/// 真实抓包样本中 URL 可能是 `https:\\/\\/host\\/path\\/f0.mp4`（serde 解析后保留 `\/`），
/// 或剪贴板直接粘贴的 `https:\/\/host\/path`。这里把所有 `\/` 归一化为 `/`。
fn normalize_url(raw: &str) -> String {
    let trimmed = trim_url_punctuation(raw.trim());
    // 先替换双重转义 \\/ -> /，再替换单层转义 \/ -> /
    trimmed.replace("\\/", "/").replace("\\", "")
}

/// 校验是否为合法的 http/https URL。
pub fn is_http_url(url: &str) -> bool {
    match Url::parse(url) {
        Ok(parsed) => {
            matches!(parsed.scheme(), "http" | "https")
                && parsed.host_str().is_some_and(|h| !h.is_empty())
        }
        Err(_) => false,
    }
}

/// 校验是否为指向视频文件（mp4/m3u8/ts）的 http/https URL。
pub fn is_video_url(url: &str) -> bool {
    if !is_http_url(url) {
        return false;
    }
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let path = parsed.path().to_ascii_lowercase();
    path.ends_with(".mp4") || path.ends_with(".m3u8") || path.ends_with(".ts")
}

fn format_url_name(url: &str, default_index: u32) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let filename = path.rsplit('/').next().unwrap_or("");
    if let Some((name, _ext)) = filename.rsplit_once('.') {
        if name.len() > 1 && !name.chars().all(|c| c.is_ascii_digit()) {
            return name.to_string();
        }
    }
    format!("Video_{default_index}")
}

#[cfg(test)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // ClassIn 真实样本（从 HTTPDebuggerSession 提取）
    // -----------------------------------------------------------------------

    /// 样本 0008：含 1 个有效 + 2 个已删除（Status=100, DeleteTime 存在）的 fileList。
    #[test]
    fn test_parse_classin_sample_filter_deleted_files() {
        let json = r#"{
            "error_info": {"errno": 1, "error": "程序正常执行(程序正常执行)"},
            "data": {
                "lessonId": 1068667507,
                "lessonName": "家长课堂《阅读还有未来吗？》 - 4",
                "lessonData": {
                    "lessonStatus": 1,
                    "vodList": [],
                    "fileList": [
                        {
                            "FileName": "",
                            "Playset": [{"Definition": "0", "Url": "https://playback.eeo.cn/794b4a11vodbj1252412222/8bdf45c45001834805391382658/f0.mp4"}],
                            "Size": "957979389",
                            "Duration": 4441,
                            "Status": "2"
                        },
                        {
                            "FileName": "",
                            "Playset": [{"Definition": "0", "Url": "https://playback.eeo.cn/deleted1/f0.mp4"}],
                            "Size": "4434323",
                            "Duration": 23,
                            "DeleteTime": 1780120125,
                            "Status": "100"
                        },
                        {
                            "FileName": "",
                            "Playset": [{"Definition": "0", "Url": "https://playback.eeo.cn/deleted2/f0.mp4"}],
                            "Size": "330676806",
                            "Duration": 1538,
                            "DeleteTime": 1780120128,
                            "Status": "100"
                        }
                    ]
                },
                "courseName": "家长课堂《阅读还有未来吗？》 - 4"
            }
        }"#;

        let videos = parse_videos(json);
        assert_eq!(videos.len(), 1, "应过滤掉 2 个已删除文件");
        assert!(videos[0].url.contains("8bdf45c4"));
        // FileName 为空 → 用 lessonName + index
        assert_eq!(videos[0].name, "家长课堂《阅读还有未来吗？》 - 4_1");
        // Size 应被解析
        assert_eq!(videos[0].file_size, 957_979_389);
    }

    /// 样本 0018：含 2 个有效文件（均 Status=2），FileName 为空。
    #[test]
    fn test_parse_classin_sample_multiple_valid_files() {
        let json = r#"{
            "error_info": {"errno": 1},
            "data": {
                "lessonName": "四大名著《水浒传》01 - 1",
                "lessonData": {
                    "fileList": [
                        {
                            "FileName": "",
                            "Playset": [{"Url": "https://playback.eeo.cn/main/f0.mp4"}],
                            "Size": "1520973243",
                            "Duration": 7203,
                            "Status": "2"
                        },
                        {
                            "FileName": "",
                            "Playset": [{"Url": "https://playback.eeo.cn/segment/f0.mp4"}],
                            "Size": "140558069",
                            "Duration": 650,
                            "Status": "2"
                        }
                    ]
                }
            }
        }"#;

        let videos = parse_videos(json);
        assert_eq!(videos.len(), 2);
        assert_eq!(videos[0].name, "四大名著《水浒传》01 - 1_1");
        assert_eq!(videos[1].name, "四大名著《水浒传》01 - 1_2");
        assert_eq!(videos[0].file_size, 1_520_973_243);
        assert_eq!(videos[1].file_size, 140_558_069);
    }

    /// 样本 0013：含 FileName 的有效文件 + 已删除文件 + 转义 URL。
    #[test]
    fn test_parse_classin_sample_with_filename_and_escaped_url() {
        let json = r#"{
            "error_info": {"errno": 1},
            "data": {
                "lessonName": "【课后/家长会】《屈原传》下 - 1",
                "lessonData": {
                    "fileList": [
                        {
                            "FileName": "",
                            "Playset": [{"Url": "https://playback.eeo.cn/deleted/f0.mp4"}],
                            "DeleteTime": 1781273532,
                            "Duration": 7200,
                            "Status": "100"
                        },
                        {
                            "FileName": "26.618家长会",
                            "Playset": [{"Url": "https://playback.eeo.cn/39ec15cd/v.f80000.mp4"}],
                            "Size": "1487071553",
                            "Duration": 6852,
                            "Status": "2"
                        }
                    ]
                },
                "courseName": "【课后/家长会】《屈原传》下-2"
            }
        }"#;

        let videos = parse_videos(json);
        assert_eq!(videos.len(), 1);
        assert_eq!(videos[0].name, "26.618家长会");
        assert!(videos[0].url.contains("v.f80000.mp4"));
    }

    /// 错误响应（errno != 1）应返回空。
    #[test]
    fn test_parse_classin_error_response_returns_empty() {
        let json = r#"{
            "error_info": {"errno": 0, "error": "未登录"},
            "data": null
        }"#;
        assert!(parse_videos(json).is_empty());
    }

    // -----------------------------------------------------------------------
    // 原有测试保持兼容
    // -----------------------------------------------------------------------

    #[test]
    fn test_parse_classin_json_lesson_data() {
        let json = r#"{
            "error_info": {"errno": 1, "error": "程序正常执行"},
            "data": {
                "lessonId": 874404893,
                "lessonName": "《儒林外史》- 4",
                "lessonData": {
                    "lessonStatus": 1,
                    "vodList": [],
                    "fileList": [
                        {
                            "FileName": "",
                            "Playset": [
                                {
                                    "Definition": "0",
                                    "Url": "https://playback.eeo.cn/794b4a11vodbj1252412222/c853dc5a1397757906862292684/f0.mp4"
                                }
                            ],
                            "Size": "388497916",
                            "Duration": 3995
                        },
                        {
                            "FileName": "20250308-L2精读《儒林外史》",
                            "Playset": [
                                {
                                    "Definition": "0",
                                    "Url": "https://playback.eeo.cn/794b4a11vodbj1252412222/7cdf98201397757906895625189/XcGaajaEfYcA.mp4"
                                }
                            ],
                            "Size": "1011954082",
                            "Duration": 4286
                        }
                    ]
                }
            }
        }"#;

        let videos = parse_videos(json);
        assert_eq!(videos.len(), 2);
        assert!(videos[0].url.starts_with("https://playback.eeo.cn"));
        assert!(videos[1].url.starts_with("https://playback.eeo.cn"));
        // 第二个文件应优先使用 FileName 作为名称
        assert_eq!(videos[1].name, "20250308-L2精读《儒林外史》");
        assert_eq!(videos[0].name, "《儒林外史》- 4_1");
    }

    #[test]
    fn test_parse_classin_json_tangshi_lesson() {
        let json = r#"{
            "error_info": {"errno": 1},
            "data": {
                "lessonName": "【唐诗妙赏】李商隐 - 4",
                "lessonData": {
                    "fileList": [
                        {
                            "FileName": "2025-2-26【唐诗妙赏】李商隐",
                            "Playset": [
                                {
                                    "Url": "https://playback.eeo.cn/bef3c64b1397757906128673131/Z3TLUMzV6d8A.mp4"
                                }
                            ]
                        }
                    ]
                }
            }
        }"#;

        let videos = parse_videos(json);
        assert_eq!(videos.len(), 1);
        assert!(videos[0].url.contains("playback.eeo.cn"));
        assert_eq!(videos[0].name, "2025-2-26【唐诗妙赏】李商隐");
    }

    #[test]
    fn test_parse_url_regex() {
        let content = r#"Some text https://example.com/video1.mp4 and https://cdn.example.com/stream.m3u8?token=abc"#;
        let videos = parse_videos(content);
        assert_eq!(videos.len(), 2);
        assert!(videos[0].url.contains(".mp4"));
        assert!(videos[1].url.contains(".m3u8"));
    }

    #[test]
    fn test_parse_empty_content() {
        assert!(parse_videos("").is_empty());
    }

    #[test]
    fn test_parse_invalid_url() {
        let content = r#"http://short not a url ftp://wrong.protocol.com/video.mp4"#;
        assert!(parse_videos(content).is_empty());
    }

    #[test]
    fn test_parse_nested_playset_urls() {
        let json = r#"{
            "data": {
                "lessonName": "Test Lesson",
                "lessonData": {
                    "fileList": [
                        {"Playset": [{"Url": "https://example.com/lesson1.mp4"}]},
                        {"Playset": [{"Url": "https://example.com/lesson2.mp4"}, {"Url": "https://example.com/lesson3.mp4"}]}
                    ]
                }
            }
        }"#;

        let videos = parse_videos(json);
        assert_eq!(videos.len(), 3);
        for video in &videos {
            assert!(video.url.starts_with("https://example.com"));
        }
    }

    #[test]
    fn test_parse_json_array_of_url_objects_no_duplicates() {
        let json = r#"{"lessonName":"Test", "videos": [{"url":"https://example.com/v1.mp4"}, {"url":"https://example.com/v2.m3u8"}]}"#;
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 2);
        assert_eq!(videos[0].name, "Test_1");
        assert_eq!(videos[1].name, "Test_2");
    }

    #[test]
    fn test_parse_json_array_of_url_strings() {
        let json = r#"{"lessonName":"T", "Playset": ["https://example.com/a.mp4", "https://example.com/b.mp4"]}"#;
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 2);
        assert!(videos.iter().any(|v| v.url.contains("a.mp4")));
        assert!(videos.iter().any(|v| v.url.contains("b.mp4")));
    }

    #[test]
    fn test_parse_json_deduplicates_same_url() {
        let json = r#"{
            "url": "https://example.com/same.mp4",
            "videos": [{"url": "https://example.com/same.mp4"}, {"url": "https://example.com/other.mp4"}]
        }"#;
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 2);
    }

    #[test]
    fn test_parse_json_without_extension_url_field() {
        let json = r#"{"data": {"lessonName": "Course", "fileList": [{"FileName": "第一讲", "Playset": [{"Url": "https://example.com/stream?id=42"}]}]}}"#;
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 1);
        assert_eq!(videos[0].name, "第一讲");
        assert_eq!(videos[0].url, "https://example.com/stream?id=42");
    }

    #[test]
    fn test_parse_invalid_json_falls_back() {
        let videos = parse_videos("not json at all but has https://x.com/video.mp4");
        assert_eq!(videos.len(), 1);
        assert!(videos[0].url.contains("video.mp4"));
    }

    #[test]
    fn test_parse_short_video_url_not_valid() {
        assert!(parse_videos("https://x/mp4").is_empty());
    }

    #[test]
    fn test_parse_ts_extension_urls() {
        let videos = parse_videos("https://cdn.example.com/segment001.ts");
        assert_eq!(videos.len(), 1);
    }

    #[test]
    fn test_parse_mixed_plain_text_urls() {
        let videos = parse_videos("download this: https://example.com/v.mp4 please");
        assert_eq!(videos.len(), 1);
        assert!(videos[0].url.contains("v.mp4"));
    }

    #[test]
    fn test_parse_trims_markdown_punctuation() {
        let videos = parse_videos("见链接 (https://example.com/video.mp4).");
        assert_eq!(videos.len(), 1);
        assert_eq!(videos[0].url, "https://example.com/video.mp4");
    }

    // -----------------------------------------------------------------------
    // 新增：反转义 / 截断文本 / ClassIn 标记
    // -----------------------------------------------------------------------

    #[test]
    fn test_parse_escaped_url_in_truncated_json() {
        // 截断的 JSON（无法被 serde 解析），但含转义 URL
        let text = r#"{"data":{"lessonName":"Test","lessonData":{"fileList":[{"FileName":"x","Playset":[{"Url":"https:\/\/playback.eeo.cn\/abc\/f0.mp4"}"#;
        let videos = parse_videos(text);
        assert_eq!(videos.len(), 1, "反转义后应能提取转义 URL");
        assert_eq!(videos[0].url, "https://playback.eeo.cn/abc/f0.mp4");
    }

    #[test]
    fn test_cleaned_for_regex_unescapes_slashes() {
        assert_eq!(
            cleaned_for_regex(r"https:\/\/a.b\/c.mp4"),
            "https://a.b/c.mp4"
        );
    }

    #[test]
    fn test_normalize_url_handles_double_escaping() {
        // 抓包工具二次转义：serde 解析后残留 \/
        assert_eq!(
            normalize_url("https:\\/\\/playback.eeo.cn\\/abc\\/f0.mp4"),
            "https://playback.eeo.cn/abc/f0.mp4"
        );
        // 单层 JSON 转义
        assert_eq!(
            normalize_url("https:\\/\\/a.b\\/c.m3u8?x=1"),
            "https://a.b/c.m3u8?x=1"
        );
        // 正常 URL 不受影响
        assert_eq!(normalize_url("https://a.b/c.mp4"), "https://a.b/c.mp4");
    }

    #[test]
    fn test_parse_classin_array_of_lessons() {
        // 粘贴了多个课程响应组成的数组
        let json = r#"[
            {"error_info":{"errno":1},"data":{"lessonName":"课程A","lessonData":{"fileList":[
                {"FileName":"A1","Playset":[{"Url":"https://eeo.cn/a/f0.mp4"}],"Status":"2"}
            ]}}},
            {"error_info":{"errno":1},"data":{"lessonName":"课程B","lessonData":{"fileList":[
                {"FileName":"B1","Playset":[{"Url":"https://eeo.cn/b/f0.mp4"}],"Status":"2"}
            ]}}}
        ]"#;
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 2);
        assert_eq!(videos[0].name, "A1");
        assert_eq!(videos[1].name, "B1");
    }

    #[test]
    fn test_parse_classin_skip_image_logo_urls() {
        // courseLogo / schoolLogo / teacherAvatar 是图片 URL，不应被当作视频
        let json = r#"{
            "error_info": {"errno": 1},
            "data": {
                "lessonName": "测试课程",
                "courseLogo": "https://static.eeo.cn/upload/images/logo_400.png",
                "schoolLogo": "https://static.eeo.cn/upload/images/school_260.png",
                "teacherAvatar": "https://static.eeo.cn/upload/images/avatar_180.jpg",
                "lessonData": {
                    "fileList": [
                        {"FileName":"正片","Playset":[{"Url":"https://playback.eeo.cn/real/f0.mp4"}],"Status":"2"}
                    ]
                }
            }
        }"#;
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 1, "图片 URL 不应被当作视频");
        assert_eq!(videos[0].name, "正片");
    }

    #[test]
    fn test_parse_classin_status_numeric_100_filtered() {
        // Status 为数字 100（而非字符串）也应过滤
        let json = r#"{
            "error_info": {"errno": 1},
            "data": {
                "lessonName": "测试",
                "lessonData": {
                    "fileList": [
                        {"FileName":"有效","Playset":[{"Url":"https://eeo.cn/ok.mp4"}],"Status": 2},
                        {"FileName":"无效","Playset":[{"Url":"https://eeo.cn/bad.mp4"}],"Status": 100}
                    ]
                }
            }
        }"#;
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 1);
        assert_eq!(videos[0].name, "有效");
    }

    // -----------------------------------------------------------------------
    // 工具函数测试
    // -----------------------------------------------------------------------

    #[test]
    fn test_format_url_name_with_extension() {
        assert_eq!(
            format_url_name("https://example.com/path/my_video.mp4", 1),
            "my_video"
        );
    }

    #[test]
    fn test_format_url_name_with_query() {
        assert_eq!(
            format_url_name("https://example.com/path/video.m3u8?token=abc", 2),
            "video"
        );
    }

    #[test]
    fn test_format_url_name_numeric() {
        assert_eq!(format_url_name("https://example.com/123.mp4", 1), "Video_1");
    }

    #[test]
    fn test_format_url_name_no_slash() {
        assert_eq!(format_url_name("video_file.mp4", 1), "video_file");
    }

    #[test]
    fn test_is_http_url() {
        assert!(is_http_url("https://example.com/video.mp4"));
        assert!(is_http_url("http://example.com/video.mp4"));
        assert!(!is_http_url("ftp://example.com/video.mp4"));
        assert!(!is_http_url("short"));
        assert!(!is_http_url("https://"));
        assert!(!is_http_url("javascript:alert(1)"));
    }

    #[test]
    fn test_is_video_url() {
        assert!(is_video_url("https://example.com/video.MP4"));
        assert!(is_video_url("https://example.com/stream.m3u8?token=1"));
        assert!(!is_video_url("https://example.com/page.html"));
        assert!(!is_video_url("https://example.com/video.mp4.exe"));
    }

    #[test]
    fn test_parse_size_string_and_number() {
        assert_eq!(
            parse_size(Some(&Value::String("957979389".into()))),
            957_979_389
        );
        assert_eq!(parse_size(Some(&Value::Number(42.into()))), 42);
        assert_eq!(parse_size(None), 0);
        assert_eq!(parse_size(Some(&Value::String("".into()))), 0);
    }

    // -----------------------------------------------------------------------
    // 真实抓包样本集成测试（来自 HTTPDebuggerSession.xml）
    // -----------------------------------------------------------------------

    /// 样本：《活着》上 —— 单文件、FileName 为空、URL 为 JSON 转义形式。
    #[test]
    fn test_real_sample_huozhe_part1() {
        let json = include_str!("tests/fixtures/sample_alive_part1.json");
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 1, "单文件课程应解析出 1 个视频");
        assert!(videos[0].url.starts_with("https://playback.eeo.cn/"));
        // FileName 为空 → 用 lessonName 兜底
        assert!(videos[0].name.starts_with("《活着》上"));
        // Size 应被解析为字节数
        assert!(videos[0].file_size > 100_000_000, "文件大小应已填充");
    }

    /// 样本：《活着》下 —— 同结构不同课程，验证标题不误配。
    #[test]
    fn test_real_sample_huozhe_part2() {
        let json = include_str!("tests/fixtures/sample_alive_part2.json");
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 1);
        assert!(videos[0].name.starts_with("《活着》下"));
        assert!(videos[0].url.contains("3905f94b5001834815965290956"));
    }

    /// 样本：家长课堂《阅读还有未来吗？》—— 1 个有效 + 2 个已删除（Status=100 + DeleteTime）。
    #[test]
    fn test_real_sample_parent_book_deleted() {
        let json = include_str!("tests/fixtures/sample_parent_book_deleted.json");
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 1, "应只保留 1 个有效录像，过滤 2 个已删除");
        assert_eq!(videos[0].name, "家长课堂《阅读还有未来吗？》 - 4_1");
        assert!(videos[0].url.contains("8bdf45c45001834805391382658"));
        assert_eq!(videos[0].file_size, 957_979_389);
    }

    /// 样本：《屈原传》家长会 —— 含 FileName 的有效文件 + 2 个已删除 + SourceType=1 转码 URL。
    #[test]
    fn test_real_sample_quyuan_family() {
        let json = include_str!("tests/fixtures/sample_quyuan_family.json");
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 1, "只保留 1 个有效录像（带 FileName）");
        assert_eq!(videos[0].name, "26.618家长会");
        // 转码 URL（v.f80000.mp4）也能正确解析
        assert!(videos[0].url.contains("v.f80000.mp4"));
        assert_eq!(videos[0].file_size, 1_487_071_553);
    }

    /// 样本：《水浒传》01 —— 2 个有效分段文件。
    #[test]
    fn test_real_sample_shuihu_two_segments() {
        let json = include_str!("tests/fixtures/sample_shuihu.json");
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 2, "两个分段都应保留");
        assert_eq!(videos[0].name, "四大名著《水浒传》01 - 1_1");
        assert_eq!(videos[1].name, "四大名著《水浒传》01 - 1_2");
        assert!(videos[0].url.contains("0f1cbfa5"));
        assert!(videos[1].url.contains("d762e1c9"));
    }

    /// 样本：头条表彰大会 —— 单文件，验证 courseName 与 lessonName 不一致时取 lessonName。
    #[test]
    fn test_real_sample_trophy_uses_lesson_name() {
        let json = include_str!("tests/fixtures/sample_trophy.json");
        let videos = parse_videos(json);
        assert_eq!(videos.len(), 1);
        // lessonName = "【赢奖学金】2025年度头条表彰大会 - 1"，courseName = "...-10"
        assert!(videos[0]
            .name
            .starts_with("【赢奖学金】2025年度头条表彰大会"));
    }

    /// 所有真实样本解析结果都应满足基本健康检查（URL 合法、名称非空）。
    #[test]
    fn test_real_samples_sanity() {
        let samples = [
            include_str!("tests/fixtures/sample_alive_part1.json"),
            include_str!("tests/fixtures/sample_alive_part2.json"),
            include_str!("tests/fixtures/sample_parent_book_deleted.json"),
            include_str!("tests/fixtures/sample_quyuan_family.json"),
            include_str!("tests/fixtures/sample_shuihu.json"),
            include_str!("tests/fixtures/sample_trophy.json"),
        ];
        for (i, sample) in samples.iter().enumerate() {
            let videos = parse_videos(sample);
            assert!(!videos.is_empty(), "样本 #{i} 不应解析为空");
            for v in &videos {
                assert!(is_http_url(&v.url), "样本 #{i} 含非法 URL: {}", v.url);
                assert!(!v.name.trim().is_empty(), "样本 #{i} 名称为空");
            }
        }
    }
}
