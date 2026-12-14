//! Small text helpers. No GUI types, so they are easy to test.

/// `1234567` -> `1,2 triệu`; small numbers stay as they are.
pub fn count(n: u64) -> String {
    match n {
        0..=9_999 => n.to_string(),
        10_000..=999_999 => format!("{:.1} nghìn", n as f64 / 1_000.0),
        _ => format!("{:.1} triệu", n as f64 / 1_000_000.0),
    }
}

pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// "5 giây trước", "3 phút trước", "2 giờ trước".
pub fn ago(seconds: u64) -> String {
    match seconds {
        0..=1 => "vừa xong".into(),
        2..=59 => format!("{seconds} giây trước"),
        60..=3599 => format!("{} phút trước", seconds / 60),
        3600..=86_399 => format!("{} giờ trước", seconds / 3600),
        _ => format!("{} ngày trước", seconds / 86_400),
    }
}

/// Docker's English status ("Up 21 hours (healthy)", "Exited (0) 3 days ago") in Vietnamese.
pub fn docker_status(status: &str) -> String {
    const PAIRS: [(&str, &str); 22] = [
        ("Up About an hour", "Chạy khoảng 1 giờ"),
        ("About a minute", "khoảng 1 phút"),
        ("Less than a second", "dưới 1 giây"),
        ("Up ", "Chạy "),
        ("Exited", "Đã thoát"),
        ("Restarting", "Đang khởi động lại"),
        ("Created", "Mới tạo"),
        ("(health: starting)", "(đang khởi động)"),
        ("(unhealthy)", "(lỗi)"),
        ("(healthy)", "(khoẻ)"),
        (" hours", " giờ"),
        (" hour", " giờ"),
        (" minutes", " phút"),
        (" minute", " phút"),
        (" seconds", " giây"),
        (" second", " giây"),
        (" days", " ngày"),
        (" day", " ngày"),
        (" weeks", " tuần"),
        (" week", " tuần"),
        (" months", " tháng"),
        (" ago", " trước"),
    ];
    PAIRS.iter().fold(status.to_string(), |text, (from, to)| text.replace(from, to))
}

pub fn percent(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.0
    } else {
        (part as f64 / whole as f64 * 100.0).min(100.0) as f32
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_in_words() {
        assert_eq!(super::count(950), "950");
        assert_eq!(super::count(15_000), "15.0 nghìn");
        assert_eq!(super::count(2_500_000), "2.5 triệu");
    }

    use super::*;

    #[test]
    fn formats_sizes() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1023), "1023 B");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(7_952_063), "7.6 MB");
        assert_eq!(bytes(23_110_942_720), "21.5 GB");
        assert_eq!(bytes(250 * 1024 * 1024), "250 MB");
    }

    #[test]
    fn translates_docker_status() {
        assert_eq!(docker_status("Up 21 hours (healthy)"), "Chạy 21 giờ (khoẻ)");
        assert_eq!(docker_status("Up About an hour"), "Chạy khoảng 1 giờ");
        assert_eq!(docker_status("Exited (0) 3 days ago"), "Đã thoát (0) 3 ngày trước");
        assert_eq!(docker_status("Up 19 minutes (healthy)"), "Chạy 19 phút (khoẻ)");
    }

    #[test]
    fn formats_ages() {
        assert_eq!(ago(0), "vừa xong");
        assert_eq!(ago(30), "30 giây trước");
        assert_eq!(ago(120), "2 phút trước");
        assert_eq!(ago(7200), "2 giờ trước");
        assert_eq!(ago(200_000), "2 ngày trước");
    }

    #[test]
    fn percent_is_safe() {
        assert_eq!(percent(1, 0), 0.0);
        assert_eq!(percent(50, 100), 50.0);
        assert_eq!(percent(150, 100), 100.0);
    }
}
