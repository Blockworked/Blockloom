use super::{Session, Value};
use std::time::Duration;

pub(super) trait Api {
    fn request(&self, method: &str, path: &str, data: &Value) -> Result<Reply, String>;
    fn origin(&self) -> &str;
    fn put_file(&self, path: &str, file: &std::path::Path) -> Result<Reply, String>;
}

pub(super) struct Reply(pub u16, pub Value);

impl Reply {
    pub fn checked(self) -> Result<Value, String> {
        match self.0 {
            200..=299 => Ok(self.1),
            401 | 403 => Err("Loom access expired: sign in again.".into()),
            429 => Err("Loom is busy: wait and try again.".into()),
            _ => Err(self.1["error"]
                .as_str()
                .unwrap_or("Loom request failed: try again.")
                .chars()
                .take(500)
                .collect()),
        }
    }
}

pub(super) struct Client<'a> {
    agent: ureq::Agent,
    session: &'a Session,
}

impl<'a> Client<'a> {
    pub fn new(session: &'a Session) -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .into();
        Self { agent, session }
    }
}

impl Api for Client<'_> {
    fn put_file(&self, path: &str, file: &std::path::Path) -> Result<Reply, String> {
        let bytes =
            std::fs::read(file).map_err(|_| "Missing game file: check the project again.")?;
        let mut response = self
            .agent
            .put(format!("{}/api/{path}", self.origin()))
            .header("Authorization", format!("Bearer {}", self.session.token()?))
            .header("Content-Type", "application/octet-stream")
            .send(bytes)
            .map_err(|_| "Pack upload failed: check your connection and retry.")?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(65536)
            .read_to_vec()
            .map_err(|_| super::INVALID)?;
        Ok(Reply(
            status,
            serde_json::from_slice(&body).map_err(|_| super::INVALID)?,
        ))
    }

    fn origin(&self) -> &str {
        self.session.origin()
    }

    fn request(&self, method: &str, path: &str, data: &Value) -> Result<Reply, String> {
        let url = format!("{}/api/{path}", self.origin());
        let auth = format!("Bearer {}", self.session.token()?);
        let mut response = match method {
            "GET" => self.agent.get(url).header("Authorization", auth).call(),
            "DELETE" => self.agent.delete(url).header("Authorization", auth).call(),
            "POST" => self
                .agent
                .post(url)
                .header("Authorization", auth)
                .header("Content-Type", "application/json")
                .send(serde_json::to_vec(data).unwrap()),
            "PUT" => self
                .agent
                .put(url)
                .header("Authorization", auth)
                .header("Content-Type", "application/json")
                .send(serde_json::to_vec(data).unwrap()),
            _ => unreachable!(),
        }
        .map_err(|_| "Could not reach Loom: check your connection and retry.")?;
        let status = response.status().as_u16();
        let limit = if method == "GET" && path.starts_with("projects/") {
            130 << 20
        } else {
            8 << 20
        };
        let bytes = response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|_| "Incomplete reply from Loom: retry the request.")?;
        let value = serde_json::from_slice(&bytes)
            .map_err(|_| "Unexpected Loom response: try again later.")?;
        Ok(Reply(status, value))
    }
}
