//! HLS (M3U8) 播放列表解析。
use anyhow::{bail, Context, Result};
use url::Url;

/// HLS 媒体分片。
#[derive(Debug, Clone, PartialEq)]
pub struct TsSegment {
    pub uri: String,
    pub duration: f64,
}

/// 主播放列表中的码率变体。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub uri: String,
    pub bandwidth: u64,
}

/// 解析后的 M3U8 播放列表。
#[derive(Debug, Clone)]
pub struct M3u8Playlist {
    pub segments: Vec<TsSegment>,
    pub variants: Vec<Variant>,
    pub is_master: bool,
    pub encrypted: bool,
}

impl M3u8Playlist {
    /// 解析 M3U8 文本，并使用 `base_url` 将相对地址解析为绝对 URL。
    pub fn parse(content: &str, base_url: &str) -> Result<Self> {
        let content = content.trim_start_matches('\u{feff}');
        let base = Url::parse(base_url).context("无效的播放列表地址")?;

        let mut segments = Vec::new();
        let mut variants = Vec::new();
        let mut current_duration = 0.0_f64;
        let mut pending_bandwidth: Option<u64> = None;
        let mut is_master = false;
        let mut encrypted = false;

        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }

            if let Some(rest) = line.strip_prefix("#EXTINF:") {
                let duration = rest.split(',').next().unwrap_or("").trim();
                current_duration = duration.parse::<f64>().unwrap_or(0.0);
                continue;
            }
            if line.starts_with("#EXT-X-STREAM-INF:") {
                is_master = true;
                pending_bandwidth = Some(parse_bandwidth(line));
                continue;
            }
            if line.starts_with("#EXT-X-KEY:") {
                if let Some(method) = parse_attribute(line, "METHOD") {
                    if !method.eq_ignore_ascii_case("NONE") && !method.is_empty() {
                        encrypted = true;
                    }
                }
                continue;
            }
            if line.starts_with('#') {
                continue;
            }

            let uri = base.join(line).context("无效的播放列表条目")?.to_string();

            if let Some(bandwidth) = pending_bandwidth.take() {
                variants.push(Variant { uri, bandwidth });
            } else {
                segments.push(TsSegment {
                    uri,
                    duration: current_duration,
                });
                current_duration = 0.0;
            }
        }

        if is_master && variants.is_empty() {
            bail!("主播放列表中没有可用的码率变体");
        }
        if !is_master && segments.is_empty() {
            bail!("M3U8 播放列表中没有分片");
        }

        Ok(Self {
            segments,
            variants,
            is_master,
            encrypted,
        })
    }

    /// 返回带宽最高的变体。
    pub fn best_variant(&self) -> Option<&Variant> {
        self.variants.iter().max_by_key(|variant| variant.bandwidth)
    }
}

fn parse_attribute(line: &str, key: &str) -> Option<String> {
    let attributes = line.split_once(':')?.1;
    for part in attributes.split(',') {
        let Some((attr_key, attr_value)) = part.split_once('=') else {
            continue;
        };
        if attr_key.trim().eq_ignore_ascii_case(key) {
            return Some(attr_value.trim().trim_matches('"').to_string());
        }
    }
    None
}

fn parse_bandwidth(line: &str) -> u64 {
    parse_attribute(line, "BANDWIDTH")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0)
}

/// 判断 URL 是否指向 M3U8 播放列表（大小写不敏感）。
pub fn is_m3u8_url(url: &str) -> bool {
    url.to_ascii_lowercase().contains("m3u8")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_basic_playlist() {
        let content = "#EXTM3U\n#EXTINF:10.0,\nsegment1.ts\n#EXTINF:20.0,\nsegment2.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/path/").unwrap();
        assert_eq!(playlist.segments.len(), 2);
        assert_eq!(
            playlist.segments[0].uri,
            "https://example.com/path/segment1.ts"
        );
        assert_eq!(playlist.segments[0].duration, 10.0);
        assert_eq!(
            playlist.segments[1].uri,
            "https://example.com/path/segment2.ts"
        );
        assert_eq!(playlist.segments[1].duration, 20.0);
        assert!(!playlist.is_master);
        assert!(!playlist.encrypted);
    }

    #[test]
    fn test_parse_absolute_paths() {
        let content = "#EXTM3U\n#EXTINF:5.0,\n/absolute/path/segment.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/path/").unwrap();
        assert_eq!(
            playlist.segments[0].uri,
            "https://example.com/absolute/path/segment.ts"
        );
    }

    #[test]
    fn test_parse_full_urls() {
        let content = "#EXTM3U\n#EXTINF:10.0,\nhttps://cdn.example.com/segment.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/path/").unwrap();
        assert_eq!(
            playlist.segments[0].uri,
            "https://cdn.example.com/segment.ts"
        );
    }

    #[test]
    fn test_parse_empty_playlist_errors() {
        assert!(M3u8Playlist::parse("#EXTM3U\n", "https://example.com/path/").is_err());
        assert!(M3u8Playlist::parse(
            "#EXTM3U\n#EXT-X-TARGETDURATION:10\n",
            "https://example.com/path/"
        )
        .is_err());
    }

    #[test]
    fn test_parse_multiple_extinf_lines() {
        let content = "#EXTM3U\n#EXTINF:5.0,\nseg1.ts\n#EXTINF:10.0,\n# comment\nseg2.ts\n#EXTINF:15.0,\nseg3.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/").unwrap();
        assert_eq!(playlist.segments.len(), 3);
        assert_eq!(playlist.segments[0].duration, 5.0);
        assert_eq!(playlist.segments[1].duration, 10.0);
        assert_eq!(playlist.segments[2].duration, 15.0);
    }

    #[test]
    fn test_parse_no_extm3u_header() {
        let content = "segment1.ts\nsegment2.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/").unwrap();
        assert_eq!(playlist.segments.len(), 2);
        assert!(!playlist.is_master);
    }

    #[test]
    fn test_is_m3u8_url() {
        assert!(is_m3u8_url("https://example.com/stream.m3u8"));
        assert!(is_m3u8_url("https://example.com/stream.m3u8?token=abc"));
        assert!(is_m3u8_url("https://example.com/stream.M3U8"));
        assert!(is_m3u8_url("https://example.com/x?fmt=m3u8"));
        assert!(!is_m3u8_url("https://example.com/video.mp4"));
        assert!(!is_m3u8_url(""));
    }

    #[test]
    fn test_parse_duration_decimal_and_title() {
        let content = "#EXTM3U\n#EXTINF:9.009,Segment Title Here\nsegment.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/").unwrap();
        assert_eq!(playlist.segments[0].duration, 9.009);
    }

    #[test]
    fn test_parse_with_comments() {
        let content = "#EXTM3U\n# comment line\n#EXTINF:5.0,\nsegment.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/").unwrap();
        assert_eq!(playlist.segments.len(), 1);
    }

    #[test]
    fn test_parse_relative_uri_with_subdirectory() {
        let content = "#EXTM3U\n#EXTINF:6.0,\nsub/dir/seg.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/hls/index.m3u8").unwrap();
        assert_eq!(
            playlist.segments[0].uri,
            "https://example.com/hls/sub/dir/seg.ts"
        );
    }

    #[test]
    fn test_parse_parent_directory_reference() {
        let content = "#EXTM3U\n#EXTINF:6.0,\n../seg.ts\n";
        let playlist =
            M3u8Playlist::parse(content, "https://example.com/hls/sub/index.m3u8").unwrap();
        assert_eq!(playlist.segments[0].uri, "https://example.com/hls/seg.ts");
    }

    #[test]
    fn test_parse_base_url_without_trailing_slash() {
        let content = "#EXTM3U\n#EXTINF:6.0,\nseg0.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/hls/index.m3u8").unwrap();
        assert_eq!(playlist.segments[0].uri, "https://example.com/hls/seg0.ts");
    }

    #[test]
    fn test_parse_absolute_path_keeps_port() {
        let content = "#EXTM3U\n#EXTINF:5.0,\n/media/seg.ts\n";
        let playlist =
            M3u8Playlist::parse(content, "https://cdn.example.com:8443/hls/index.m3u8").unwrap();
        assert_eq!(
            playlist.segments[0].uri,
            "https://cdn.example.com:8443/media/seg.ts"
        );
    }

    #[test]
    fn test_parse_crlf_line_endings() {
        let content = "#EXTM3U\r\n#EXTINF:10.0,\r\nseg1.ts\r\n#EXTINF:20.0,\r\nseg2.ts\r\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/").unwrap();
        assert_eq!(playlist.segments.len(), 2);
        assert_eq!(playlist.segments[0].duration, 10.0);
        assert_eq!(playlist.segments[1].duration, 20.0);
    }

    #[test]
    fn test_parse_utf8_bom_header() {
        let content = "\u{feff}#EXTM3U\n#EXTINF:5.0,\nseg.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/").unwrap();
        assert_eq!(playlist.segments.len(), 1);
        assert_eq!(playlist.segments[0].uri, "https://example.com/seg.ts");
    }

    #[test]
    fn test_parse_blank_lines_between_segments() {
        let content = "#EXTM3U\n\n#EXTINF:5.0,\n\nseg.ts\n\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/").unwrap();
        assert_eq!(playlist.segments.len(), 1);
    }

    #[test]
    fn test_parse_segment_with_query_string() {
        let content = "#EXTM3U\n#EXTINF:5.0,\nseg.ts?token=abc&exp=123\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/hls/").unwrap();
        assert_eq!(
            playlist.segments[0].uri,
            "https://example.com/hls/seg.ts?token=abc&exp=123"
        );
    }

    #[test]
    fn test_parse_duration_resets_between_segments() {
        let content = "#EXTM3U\n#EXTINF:7.0,\nseg1.ts\nseg2.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/").unwrap();
        assert_eq!(playlist.segments[0].duration, 7.0);
        assert_eq!(playlist.segments[1].duration, 0.0);
    }

    #[test]
    fn test_parse_master_playlist_variants() {
        let content = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1280000,RESOLUTION=640x360\nlow/index.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=2560000,RESOLUTION=1280x720\nhigh/index.m3u8\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/master.m3u8").unwrap();
        assert!(playlist.is_master);
        assert!(playlist.segments.is_empty());
        assert_eq!(playlist.variants.len(), 2);
        assert_eq!(
            playlist.variants[0].uri,
            "https://example.com/low/index.m3u8"
        );
        assert_eq!(playlist.variants[0].bandwidth, 1_280_000);
        assert_eq!(
            playlist.variants[1].uri,
            "https://example.com/high/index.m3u8"
        );
        assert_eq!(playlist.best_variant().unwrap().bandwidth, 2_560_000);
    }

    #[test]
    fn test_parse_encrypted_playlist_flag() {
        let content = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"https://example.com/key\"\n#EXTINF:5.0,\nseg.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/").unwrap();
        assert!(playlist.encrypted);
    }

    #[test]
    fn test_parse_unencrypted_key_method_none() {
        let content = "#EXTM3U\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:5.0,\nseg.ts\n";
        let playlist = M3u8Playlist::parse(content, "https://example.com/").unwrap();
        assert!(!playlist.encrypted);
    }

    #[test]
    fn test_parse_invalid_base_url_errors() {
        assert!(M3u8Playlist::parse("#EXTM3U\nseg.ts\n", "not a url").is_err());
    }
}
