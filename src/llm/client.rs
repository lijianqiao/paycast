//! OpenAI 兼容 HTTP 客户端封装（基于 reqwest + rustls-tls，零 OpenSSL 外部依赖）。

use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::game::pixel_decoder::decode_llm_response;
use crate::game::sprites::CatchItem;
use crate::llm::prompt::build_prompt;
use crate::storage::db::LlmConfig;

#[derive(Debug, Serialize)]
struct ChatCompletionRequest {
    model: String,
    temperature: f32,
    messages: Vec<ChatMessage>,
}

#[derive(Debug, Serialize)]
struct ChatMessage {
    role: &'static str,
    content: String,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatReplyMessage,
}

#[derive(Debug, Deserialize)]
struct ChatReplyMessage {
    content: Option<String>,
}

/// OpenAI 兼容 LLM 客户端
pub struct LlmClient {
    http: reqwest::Client,
}

impl LlmClient {
    pub fn new() -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .context("初始化 reqwest HTTP 客户端失败")?;
        Ok(Self { http })
    }

    /// 请求 LLM 生成一条像素海货并经严格容错解码器校验
    pub async fn generate_fish(&self, cfg: &LlmConfig, context_tag: &str) -> Result<CatchItem> {
        if !cfg.is_configured() {
            bail!("未配置 LLM API Key 或 Endpoint");
        }

        let (system_prompt, user_prompt) = build_prompt(cfg.mode, context_tag);
        let url = format!(
            "{}/chat/completions",
            cfg.api_endpoint.trim_end_matches('/')
        );

        let payload = ChatCompletionRequest {
            model: cfg.model.clone(),
            temperature: 0.9,
            messages: vec![
                ChatMessage {
                    role: "system",
                    content: system_prompt,
                },
                ChatMessage {
                    role: "user",
                    content: user_prompt,
                },
            ],
        };

        let resp = self
            .http
            .post(&url)
            .bearer_auth(&cfg.api_key)
            .json(&payload)
            .send()
            .await
            .context("请求 LLM 接口网络失败")?;

        let status = resp.status();
        if !status.is_success() {
            bail!("LLM 接口返回非成功状态码: {status}");
        }

        let body: ChatCompletionResponse = resp.json().await.context("解析 LLM HTTP 响应失败")?;
        let content = body
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .context("LLM 响应缺少 choices[0].message.content")?;

        decode_llm_response(&content)
    }

    /// 为图鉴中的鱼获生成“大厨菜谱 / 摸鱼古董鉴定”点评（结果将缓存到 SQLite 避免重复消耗 Token）
    pub async fn generate_appraisal(
        &self,
        cfg: &LlmConfig,
        name: &str,
        rarity: &str,
        weight_g: u32,
        flavor_text: &str,
    ) -> Result<String> {
        if !cfg.is_configured() {
            bail!("请先在设置页配置 LLM API Key");
        }

        let url = format!(
            "{}/chat/completions",
            cfg.api_endpoint.trim_end_matches('/')
        );
        let payload = ChatCompletionRequest {
            model: cfg.model.clone(),
            temperature: 0.85,
            messages: vec![
                ChatMessage {
                    role: "system",
                    content: "你是《带薪甩竿》的海货鉴定师兼深夜食堂大厨。\
                              请用 60~100 字以内、轻松幽默的中文输出两句：\
                              第一句【摸鱼估值】给出荒诞的职场估价；\
                              第二句【大厨建议】给出脑洞料理或工位摆放建议。不要使用 Markdown。"
                        .to_string(),
                },
                ChatMessage {
                    role: "user",
                    content: format!(
                        "请鉴定这条刚钓起的海货：名称={name}，稀有度={rarity}，重量={weight_g}g，简介={flavor_text}"
                    ),
                },
            ],
        };

        let resp = self
            .http
            .post(&url)
            .bearer_auth(&cfg.api_key)
            .json(&payload)
            .send()
            .await
            .context("请求 LLM 鉴定接口失败")?;

        if !resp.status().is_success() {
            bail!("LLM 鉴定接口返回状态码: {}", resp.status());
        }

        let body: ChatCompletionResponse = resp.json().await.context("解析 LLM 鉴定响应失败")?;
        let content = body
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .context("LLM 鉴定内容为空")?;

        Ok(content)
    }
}
