//! 本地脱敏职场彩蛋场景提取（默认关闭）。
//!
//! 隐私红线：
//! - 仅读取前台进程可执行文件名与本地时间段，在本地映射为有限的抽象标签；
//! - 严禁读取或上传任何窗口标题、文档名、URL 或剪贴板内容。

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::PWSTR;

/// 根据开关状态提取本地脱敏职场标签；关闭时固定返回 `"general"`
pub fn detect_context_tag(enabled: bool) -> &'static str {
    if !enabled {
        return "general";
    }

    // 1. 优先识别特殊摸鱼时段（周五下午 / 深夜加班）
    // SAFETY: GetLocalTime 为只读本地系统时钟查询。
    let st = unsafe { GetLocalTime() };
    if let Some(time_tag) = classify_time_slot(st.wDayOfWeek, st.wHour) {
        return time_tag;
    }

    // 2. 仅按前台进程可执行文件名做本地粗粒度归类
    if let Some(exe_name) = foreground_process_exe_name() {
        return classify_process_name(&exe_name);
    }

    "general"
}

/// 纯函数：按星期（0=周日, 5=周五）与小时识别特殊时段彩蛋
pub fn classify_time_slot(day_of_week: u16, hour: u16) -> Option<&'static str> {
    if day_of_week == 5 && (15..=19).contains(&hour) {
        return Some("friday_afternoon");
    }
    if !(6..22).contains(&hour) {
        return Some("overtime_night");
    }
    if (8..=9).contains(&hour) {
        return Some("morning_coffee");
    }
    None
}

/// 纯函数：将进程可执行文件名映射为脱敏抽象标签
pub fn classify_process_name(exe_name: &str) -> &'static str {
    match exe_name.trim().to_ascii_lowercase().as_str() {
        "code.exe"
        | "cursor.exe"
        | "windsurf.exe"
        | "devenv.exe"
        | "idea64.exe"
        | "rustrover64.exe"
        | "clion64.exe"
        | "pycharm64.exe"
        | "webstorm64.exe"
        | "windowsterminal.exe"
        | "powershell.exe"
        | "pwsh.exe"
        | "wt.exe" => "coding",

        "wemeetapp.exe" | "teams.exe" | "ms-teams.exe" | "zoom.exe" | "feishu.exe" | "lark.exe"
        | "dingtalk.exe" | "wxwork.exe" => "meeting",

        "winword.exe" | "excel.exe" | "powerpnt.exe" | "wps.exe" | "et.exe" | "wpp.exe"
        | "obsidian.exe" | "notion.exe" => "document",

        "chrome.exe" | "msedge.exe" | "firefox.exe" | "brave.exe" | "arc.exe" => "browser",

        _ => "general",
    }
}

fn foreground_process_exe_name() -> Option<String> {
    // SAFETY: 仅查询前台窗口 PID 与受限进程映像名，不读取窗口标题，句柄使用完毕后 CloseHandle。
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }

        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 260];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);

        if !ok || len == 0 {
            return None;
        }

        let full_path = String::from_utf16_lossy(&buf[..len as usize]);
        full_path
            .rsplit(['\\', '/'])
            .next()
            .map(ToString::to_string)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_processes_and_time_slots_safely() {
        assert_eq!(classify_process_name("Code.exe"), "coding");
        assert_eq!(classify_process_name("wemeetapp.exe"), "meeting");
        assert_eq!(classify_process_name("EXCEL.EXE"), "document");
        assert_eq!(classify_process_name("chrome.exe"), "browser");
        assert_eq!(classify_process_name("unknown_app.exe"), "general");

        assert_eq!(classify_time_slot(5, 17), Some("friday_afternoon"));
        assert_eq!(classify_time_slot(2, 23), Some("overtime_night"));
        assert_eq!(classify_time_slot(1, 8), Some("morning_coffee"));
        assert_eq!(classify_time_slot(3, 14), None);
    }
}
