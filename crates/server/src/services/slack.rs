//! `backend/src/utils/slack.ts`.

use std::sync::Arc;

use serde::Serialize;

use crate::app::App;

/// Tells a Slack channel, without waiting: an answer never depends on it.
/// Nothing happens when `SLACK_WEBHOOK_URL` is unset.
pub fn notify(app: &Arc<App>, channel: &str, text: String) {
    #[derive(Serialize)]
    struct Message {
        channel: String,
        text: String,
    }
    if app.config.slack_webhook.is_none() {
        return;
    }
    let (app, channel) = (app.clone(), channel.to_owned());
    tokio::spawn(async move {
        let Some(url) = &app.config.slack_webhook else {
            return;
        };
        let message = Message { channel, text };
        if let Err(error) = app.outbound.post_json(url, &message).await {
            eprintln!("Slack notification failed: {error}");
        }
    });
}
