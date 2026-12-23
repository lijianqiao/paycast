//! 按需启动的 Slint 图鉴、摸鱼战绩与设置窗口（运行于 `--encyclopedia` 独立子进程）。
//!
//! 优势：
//! - 窗口关闭后进程直接退出，向操作系统 100% 归还 Slint / winit / 字体缓存内存，
//!   常驻挂机小窗内存永远保持在 8~15 MB；
//! - 避免 Windows 下 winit 与主 Win32 消息循环争夺线程亲和性。

use std::rc::Rc;

use anyhow::{Context, Result};
use slint::{
    Color, ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};

use crate::game::renderer::Rgba;
use crate::game::sprites::Rarity;
use crate::llm::client::LlmClient;
use crate::llm::prompt::GenerationMode;
use crate::storage::db::{AppSettings, CatchRecord, LlmConfig, PayCastDb, default_db_path};

slint::include_modules!();

/// 从 SQLite 保存的 `palette_json` 与 `matrix_text` 重建锐利的 16×16 `slint::Image`
fn build_sprite_image(palette_json: &str, matrix_text: &str) -> Image {
    let palette: Vec<Rgba> = serde_json::from_str(palette_json).unwrap_or_default();
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(16, 16);
    let pixels = buffer.make_mut_slice();

    for (y, row) in matrix_text.lines().take(16).enumerate() {
        for (x, ch) in row.chars().take(16).enumerate() {
            if let Some(idx) = ch.to_digit(16)
                && idx > 0
                && let Some(&c) = palette.get(idx as usize)
            {
                pixels[y * 16 + x] = Rgba8Pixel::new(c.r, c.g, c.b, c.a);
            }
        }
    }

    Image::from_rgba8(buffer)
}

fn record_to_row(r: &CatchRecord) -> CatchRow {
    let rarity = Rarity::from_str_lossy(&r.rarity);
    let c = rarity.accent_rgba();
    let ai_note = r.ai_extra_note.clone().unwrap_or_default();
    let has_ai_note = !ai_note.trim().is_empty();

    // 柔和的低饱和胶囊底色（与深蓝灰玻璃卡片融为一体）
    let bg = Rgba::lerp(Rgba::new(26, 32, 50, 255), c, 0.16);

    CatchRow {
        id: r.id as i32,
        name: SharedString::from(&r.name),
        rarity_label: SharedString::from(rarity.label_zh()),
        rarity_color: Color::from_rgb_u8(c.r, c.g, c.b),
        rarity_bg: Color::from_rgb_u8(bg.r, bg.g, bg.b),
        weight_text: SharedString::from(format!("{} g", r.weight_g)),
        flavor_text: SharedString::from(&r.flavor_text),
        context_tag: SharedString::from(&r.context_tag),
        ai_note: SharedString::from(ai_note),
        has_ai_note,
        sprite: build_sprite_image(&r.palette_json, &r.matrix_text),
    }
}

fn reload_catches_and_stats(win: &EncyclopediaWindow, rarity: &str, keyword: &str) {
    let db_path = default_db_path();
    let Ok(db) = PayCastDb::open(&db_path) else {
        win.set_status_tip(SharedString::from("读取本地数据库失败"));
        return;
    };

    if let Ok(records) = db.list_catches(rarity, keyword) {
        let rows: Vec<CatchRow> = records.iter().map(record_to_row).collect();
        win.set_catches(ModelRc::from(Rc::new(VecModel::from(rows))));
    }

    if let Ok(summary) = db.load_slacking_summary() {
        win.set_stat_total_catches(SharedString::from(format!("{} 条", summary.total_catches)));
        win.set_stat_today_catches(SharedString::from(format!("{} 条", summary.today_catches)));
        win.set_stat_total_weight(SharedString::from(format!("{} g", summary.total_weight_g)));
        win.set_stat_heaviest_name(SharedString::from(&summary.heaviest_name));
        if summary.heaviest_weight_g > 0 {
            win.set_stat_heaviest_weight(SharedString::from(format!(
                "{} g",
                summary.heaviest_weight_g
            )));
            // 为鱼王奖杯卡匹配其像素图
            if let Ok(all) = db.list_catches("all", "")
                && let Some(king) = all.iter().max_by_key(|r| r.weight_g)
            {
                win.set_stat_heaviest_sprite(build_sprite_image(
                    &king.palette_json,
                    &king.matrix_text,
                ));
                win.set_stat_has_heaviest(true);
            }
        } else {
            win.set_stat_heaviest_weight(SharedString::new());
            win.set_stat_has_heaviest(false);
        }
        let mins = summary.total_slacking_seconds / 60;
        let secs = summary.total_slacking_seconds % 60;
        win.set_stat_slacking_time(SharedString::from(format!("{mins} 分 {secs} 秒")));
    }
}

fn load_settings_into_ui(win: &EncyclopediaWindow) {
    let db_path = default_db_path();
    let Ok(db) = PayCastDb::open(&db_path) else {
        return;
    };
    if let Ok(settings) = db.load_app_settings() {
        win.set_cfg_endpoint(SharedString::from(&settings.llm.api_endpoint));
        win.set_cfg_has_saved_key(!settings.llm.api_key.trim().is_empty());
        win.set_cfg_model(SharedString::from(&settings.llm.model));
        win.set_cfg_freehand_mode(settings.llm.mode == GenerationMode::FreehandMatrix);
        win.set_cfg_daily_quota(SharedString::from(settings.llm.daily_quota.to_string()));
        win.set_cfg_muted(settings.muted);
        win.set_cfg_context_easter_egg(settings.context_easter_egg);
    }
}

/// 启动 Slint 图鉴、摸鱼战绩与设置窗口（关闭窗口即退出释放全部内存）
pub fn run_encyclopedia_window() -> Result<()> {
    let win = EncyclopediaWindow::new().context("初始化 Slint 图鉴窗口失败")?;

    reload_catches_and_stats(&win, "all", "");
    load_settings_into_ui(&win);

    // 筛选与搜索回调
    {
        let weak = win.as_weak();
        win.on_filter_changed(move |rarity, keyword| {
            if let Some(w) = weak.upgrade() {
                reload_catches_and_stats(&w, rarity.as_str(), keyword.as_str());
            }
        });
    }

    // 刷新回调
    {
        let weak = win.as_weak();
        win.on_refresh_all(move || {
            if let Some(w) = weak.upgrade() {
                let r = w.get_rarity_filter();
                let k = w.get_search_keyword();
                reload_catches_and_stats(&w, r.as_str(), k.as_str());
            }
        });
    }

    // 保存设置回调（API Key 经 DPAPI 加密入库）
    {
        let weak = win.as_weak();
        win.on_save_settings(move || {
            let Some(w) = weak.upgrade() else {
                return;
            };
            let db_path = default_db_path();
            let Ok(db) = PayCastDb::open(&db_path) else {
                w.set_status_tip(SharedString::from("保存失败：无法打开数据库"));
                return;
            };

            let existing = db.load_app_settings().unwrap_or_default();
            let input_key = w.get_cfg_api_key().to_string();
            let final_key = if input_key.trim().is_empty() {
                existing.llm.api_key
            } else {
                input_key.trim().to_string()
            };

            let quota = w
                .get_cfg_daily_quota()
                .trim()
                .parse::<u32>()
                .unwrap_or(50)
                .clamp(1, 500);

            let new_settings = AppSettings {
                llm: LlmConfig {
                    api_endpoint: w.get_cfg_endpoint().to_string(),
                    api_key: final_key.clone(),
                    model: w.get_cfg_model().to_string(),
                    mode: if w.get_cfg_freehand_mode() {
                        GenerationMode::FreehandMatrix
                    } else {
                        GenerationMode::ArchetypeColoring
                    },
                    daily_quota: quota,
                },
                muted: w.get_cfg_muted(),
                context_easter_egg: w.get_cfg_context_easter_egg(),
            };

            match db.save_app_settings(&new_settings) {
                Ok(()) => {
                    w.set_cfg_api_key(SharedString::new());
                    w.set_cfg_has_saved_key(!final_key.is_empty());
                    w.set_status_tip(SharedString::from("已保存并加密"));
                }
                Err(err) => {
                    w.set_status_tip(SharedString::from(format!("保存失败: {err}")));
                }
            }
        });
    }

    // AI 大厨菜谱 / 古董鉴定回调（后台异步请求并持久化缓存到 SQLite）
    {
        let weak = win.as_weak();
        win.on_request_appraisal(move |catch_id| {
            let Some(w) = weak.upgrade() else {
                return;
            };
            w.set_status_tip(SharedString::from("正在邀请 AI 鉴定师点评..."));

            let weak_cb = w.as_weak();
            std::thread::spawn(move || {
                let outcome = run_appraisal_blocking(catch_id as i64);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win_ref) = weak_cb.upgrade() {
                        match outcome {
                            Ok(()) => {
                                let r = win_ref.get_rarity_filter();
                                let k = win_ref.get_search_keyword();
                                reload_catches_and_stats(&win_ref, r.as_str(), k.as_str());
                                win_ref.set_status_tip(SharedString::from("鉴定完成并已缓存"));
                            }
                            Err(err) => {
                                win_ref
                                    .set_status_tip(SharedString::from(format!("鉴定失败: {err}")));
                            }
                        }
                    }
                });
            });
        });
    }

    win.run().context("运行 Slint 图鉴事件循环失败")?;
    Ok(())
}

fn run_appraisal_blocking(catch_id: i64) -> Result<()> {
    let db_path = default_db_path();
    let db = PayCastDb::open(&db_path)?;
    let cfg = db.load_effective_llm_config()?;

    let records = db.list_catches("all", "")?;
    let target = records
        .into_iter()
        .find(|r| r.id == catch_id)
        .context("未找到对应鱼获记录")?;

    if target
        .ai_extra_note
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        return Ok(());
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("创建临时 Tokio 运行时失败")?;
    let client = LlmClient::new()?;
    let note = rt.block_on(client.generate_appraisal(
        &cfg,
        &target.name,
        &target.rarity,
        target.weight_g,
        &target.flavor_text,
    ))?;

    db.update_ai_extra_note(catch_id, &note)?;
    Ok(())
}
