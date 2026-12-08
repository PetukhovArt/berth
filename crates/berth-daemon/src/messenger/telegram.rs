use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

use super::{curl, curl_line};
use crate::config::Config;

const API: &str = "https://api.telegram.org";
const CALL_SECS: u64 = 20;
const POLL_SLACK_SECS: u64 = 15;

#[derive(Clone)]
pub(crate) struct Bot {
    token: String,
    api: String,
}

#[derive(Clone)]
pub(crate) struct Link {
    pub bot: Bot,
    pub chat: Value,
}

impl Link {
    pub fn from_config(config: &Config) -> Option<Self> {
        let token = config.messenger_telegram_token.as_deref()?.trim();
        let chat = config.messenger_telegram_chat.clone()?;
        (!token.is_empty()).then(|| Self {
            bot: Bot {
                token: token.to_owned(),
                api: API.to_owned(),
            },
            chat,
        })
    }

    #[cfg(test)]
    pub fn at(api: &str, token: &str, chat: Value) -> Self {
        Self {
            bot: Bot {
                token: token.to_owned(),
                api: api.to_owned(),
            },
            chat,
        }
    }

    pub async fn send_text(&self, text: &str, reply_to: Option<i64>) -> Result<i64> {
        let mut body = json!({ "chat_id": self.chat, "text": text });
        if let Some(message) = reply_to {
            body["reply_parameters"] =
                json!({ "message_id": message, "allow_sending_without_reply": true });
        }
        let config = curl_line("url", &self.bot.method("sendMessage"))
            + &curl_line("header", "Content-Type: application/json")
            + &curl_line("data", &body.to_string());
        message_id(&self.bot.call(&config, CALL_SECS).await?)
    }

    async fn post(&self, method: &str, body: &Value) -> Result<Value> {
        let config = curl_line("url", &self.bot.method(method))
            + &curl_line("header", "Content-Type: application/json")
            + &curl_line("data", &body.to_string());
        self.bot.call(&config, CALL_SECS).await
    }

    pub async fn create_topic(&self, name: &str) -> Result<i64> {
        let topic = self
            .post(
                "createForumTopic",
                &json!({ "chat_id": self.chat, "name": name }),
            )
            .await?;
        topic["message_thread_id"]
            .as_i64()
            .context("Telegram did not return a topic id")
    }

    pub async fn send_buttons(
        &self,
        text: &str,
        topic: Option<i64>,
        buttons: &[(&str, String)],
    ) -> Result<i64> {
        let row: Vec<Value> = buttons
            .iter()
            .map(|(label, data)| json!({ "text": label, "callback_data": data }))
            .collect();
        let mut body = json!({
            "chat_id": self.chat,
            "text": text,
            "reply_markup": { "inline_keyboard": [row] },
        });
        if let Some(topic) = topic {
            body["message_thread_id"] = json!(topic);
        }
        message_id(&self.post("sendMessage", &body).await?)
    }

    pub async fn settle_buttons(&self, message: i64, note: &str) -> Result<()> {
        self.post(
            "editMessageReplyMarkup",
            &json!({ "chat_id": self.chat, "message_id": message, "reply_markup": { "inline_keyboard": [] } }),
        )
        .await?;
        let mut body = json!({ "chat_id": self.chat, "text": note });
        body["reply_parameters"] =
            json!({ "message_id": message, "allow_sending_without_reply": true });
        self.post("sendMessage", &body).await.map(|_| ())
    }

    pub async fn answer_button(&self, callback: &str, note: &str) -> Result<()> {
        self.post(
            "answerCallbackQuery",
            &json!({ "callback_query_id": callback, "text": note }),
        )
        .await
        .map(|_| ())
    }
}

fn message_id(result: &Value) -> Result<i64> {
    result["message_id"]
        .as_i64()
        .context("Telegram did not return a message id")
}

impl Bot {
    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn id(&self) -> Option<i64> {
        self.token.split(':').next()?.parse().ok()
    }

    fn method(&self, name: &str) -> String {
        format!("{}/bot{}/{name}", self.api, self.token)
    }

    async fn call(&self, config: &str, max_secs: u64) -> Result<Value> {
        let body = curl(config, max_secs).await?;
        let reply: Value = serde_json::from_slice(&body).context("Telegram sent no JSON")?;
        ensure!(
            reply["ok"].as_bool() == Some(true),
            "{}",
            reply["description"]
                .as_str()
                .unwrap_or("Telegram refused the call")
        );
        Ok(reply["result"].clone())
    }

    pub async fn updates(&self, offset: i64, wait_secs: u64) -> Result<Vec<Value>> {
        let url = format!(
            "{}?offset={offset}&timeout={wait_secs}&allowed_updates=%5B%22message%22%2C%22callback_query%22%5D",
            self.method("getUpdates")
        );
        let result = self
            .call(&curl_line("url", &url), wait_secs + POLL_SLACK_SECS)
            .await?;
        Ok(result.as_array().cloned().unwrap_or_default())
    }
}
