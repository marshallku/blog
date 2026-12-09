use std::env::var;

use anyhow::{Context, Result};

const DEFAULT_PORT: u16 = 8080;
const DEFAULT_SITE_URL: &str = "https://marshallku.com";
const DEFAULT_AUTHOR_NAME: &str = "Marshall K";

#[derive(Clone, Debug)]
pub struct Config {
    pub port: u16,
    /// Base URL of blog-backend, without a trailing slash.
    pub api_url: String,
    /// Public blog origin, used to link each comment to its post.
    pub site_url: String,
    /// Display name put on replies; existing author replies in the database carry this name.
    pub author_name: String,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let port = match var("PORT") {
            Ok(port) => port.parse().context("PORT must be a port number")?,
            Err(_) => DEFAULT_PORT,
        };
        let api_url = var("BLOG_API_URL").context("BLOG_API_URL must be set")?;

        Ok(Self {
            port,
            api_url: api_url.trim_end_matches('/').to_string(),
            site_url: var("SITE_URL")
                .unwrap_or_else(|_| DEFAULT_SITE_URL.to_string())
                .trim_end_matches('/')
                .to_string(),
            author_name: var("AUTHOR_NAME").unwrap_or_else(|_| DEFAULT_AUTHOR_NAME.to_string()),
        })
    }
}
