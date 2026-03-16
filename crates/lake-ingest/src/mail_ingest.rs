use anyhow::{Context, Result};
use lake_core::metadata::{ColumnSchema, DataSourceMeta, DataSourceType, TableSchema};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tracing::{error, info, warn};

/// IMAP 连接配置
#[derive(Debug, Clone, Deserialize)]
pub struct ImapConfig {
    /// IMAP 服务器地址 (如 "imap.gmail.com")
    pub host: String,
    /// IMAP 端口 (默认 993 for TLS)
    #[serde(default = "default_port")]
    pub port: u16,
    /// 用户名/邮箱地址
    pub username: String,
    /// 密码或应用专用密码
    pub password: String,
    /// 是否使用 TLS (默认 true)
    #[serde(default = "default_tls")]
    pub use_tls: bool,
    /// 邮箱文件夹 (默认 "INBOX")
    #[serde(default = "default_mailbox")]
    pub mailbox: String,
    /// 最大拉取邮件数 (默认 50)
    #[serde(default = "default_max_emails")]
    pub max_emails: u32,
    /// 搜索条件 (IMAP SEARCH 语法, 默认 "ALL")
    /// 例如: "UNSEEN", "SINCE 01-Jan-2024", "FROM boss@company.com"
    #[serde(default = "default_search_query")]
    pub search_query: String,
}

fn default_port() -> u16 {
    993
}
fn default_tls() -> bool {
    true
}
fn default_mailbox() -> String {
    "INBOX".to_string()
}
fn default_max_emails() -> u32 {
    50
}
fn default_search_query() -> String {
    "ALL".to_string()
}

/// 解析后的单封邮件
#[derive(Debug, Clone, Serialize)]
pub struct ParsedEmail {
    /// 邮件唯一标识 (Message-ID header)
    pub message_id: String,
    /// 发件人
    pub from: String,
    /// 收件人
    pub to: String,
    /// 主题
    pub subject: String,
    /// 日期 (RFC2822 格式字符串)
    pub date: String,
    /// 纯文本正文
    pub body_text: String,
    /// 正文长度
    pub body_length: usize,
    /// 附件文件名列表
    pub attachments: Vec<String>,
    /// 原始邮件大小(字节)
    pub raw_size: usize,
}

/// 邮件拉取结果汇总
#[derive(Debug, Clone, Serialize)]
pub struct MailFetchResult {
    /// 成功解析的邮件列表
    pub emails: Vec<ParsedEmail>,
    /// 邮箱文件夹
    pub mailbox: String,
    /// 搜索到的邮件总数
    pub total_found: usize,
    /// 成功解析数
    pub parsed_count: usize,
    /// 解析失败数
    pub failed_count: usize,
}

// =============================================
//  极简 IMAP 客户端 — 完全绕过 async-imap 的 imap-proto 解析器
//  async-imap 有已知 bug (Issue #71)：解析大邮件 FETCH 响应时
//  imap-proto 的 nom 解析器会触发 TakeWhile1 / incomplete data 错误，
//  导致连接被毒化。这里自己实现 IMAP 协议的核心命令。
// =============================================

/// 极简 IMAP session：直接操作 TCP/TLS 字节流
struct RawImapSession<S: AsyncReadExt + AsyncWriteExt + Unpin> {
    reader: BufReader<tokio::io::ReadHalf<S>>,
    writer: tokio::io::WriteHalf<S>,
    tag_counter: u32,
}

impl<S: AsyncReadExt + AsyncWriteExt + Unpin> RawImapSession<S> {
    fn new(stream: S) -> Self {
        let (read_half, write_half) = tokio::io::split(stream);
        Self {
            reader: BufReader::new(read_half),
            writer: write_half,
            tag_counter: 0,
        }
    }

    /// 生成下一个 IMAP tag (A0001, A0002, ...)
    fn next_tag(&mut self) -> String {
        self.tag_counter += 1;
        format!("A{:04}", self.tag_counter)
    }

    /// 读取一行（CRLF 结尾），返回去掉 CRLF 的内容
    async fn read_line(&mut self) -> Result<String> {
        let mut line = String::new();
        self.reader
            .read_line(&mut line)
            .await
            .with_context(|| "Failed to read IMAP line")?;
        // 去掉尾部 \r\n
        if line.ends_with('\n') {
            line.pop();
        }
        if line.ends_with('\r') {
            line.pop();
        }
        Ok(line)
    }

    /// 读取服务器 greeting (连接后的第一行 * OK ...)
    async fn read_greeting(&mut self) -> Result<String> {
        let line = self.read_line().await?;
        if !line.starts_with("* OK") && !line.starts_with("* PREAUTH") {
            return Err(anyhow::anyhow!("Unexpected IMAP greeting: {}", line));
        }
        Ok(line)
    }

    /// 发送命令并等待完成标签行，收集所有非标签响应行
    /// 返回 (untagged_lines, tag_result_line)
    async fn send_command(&mut self, command: &str) -> Result<(Vec<String>, String)> {
        let tag = self.next_tag();
        let cmd_line = format!("{} {}\r\n", tag, command);
        self.writer
            .write_all(cmd_line.as_bytes())
            .await
            .with_context(|| format!("Failed to send IMAP command: {}", command))?;
        self.writer.flush().await?;

        let mut untagged = Vec::new();
        loop {
            let line = self.read_line().await?;
            if line.starts_with(&tag) {
                // 这是标签完成行，如 "A0001 OK ..."
                return Ok((untagged, line));
            }
            untagged.push(line);
        }
    }

    /// 发送命令并检查 OK
    async fn send_command_ok(&mut self, command: &str) -> Result<Vec<String>> {
        let (untagged, tag_line) = self.send_command(command).await?;
        // tag_line 格式: "Axxxx OK ..." 或 "Axxxx NO ..." 或 "Axxxx BAD ..."
        let parts: Vec<&str> = tag_line.splitn(3, ' ').collect();
        if parts.len() < 2 || parts[1] != "OK" {
            return Err(anyhow::anyhow!("IMAP command failed: {}", tag_line));
        }
        Ok(untagged)
    }

    /// LOGIN 命令
    async fn login(&mut self, username: &str, password: &str) -> Result<()> {
        // IMAP LOGIN 需要引号包裹参数
        let cmd = format!("LOGIN \"{}\" \"{}\"", username, password);
        self.send_command_ok(&cmd).await?;
        Ok(())
    }

    /// SELECT 命令，返回邮箱信息
    async fn select(&mut self, mailbox: &str) -> Result<u32> {
        let cmd = format!("SELECT \"{}\"", mailbox);
        let lines = self.send_command_ok(&cmd).await?;
        // 找 * N EXISTS
        let mut exists = 0u32;
        for line in &lines {
            if line.ends_with(" EXISTS") {
                if let Some(num_str) = line.strip_prefix("* ") {
                    if let Some(num_str) = num_str.strip_suffix(" EXISTS") {
                        exists = num_str.parse().unwrap_or(0);
                    }
                }
            }
        }
        Ok(exists)
    }

    /// UID SEARCH 命令，返回 UID 列表
    async fn uid_search(&mut self, search_query: &str) -> Result<Vec<u32>> {
        let cmd = format!("UID SEARCH {}", search_query);
        let lines = self.send_command_ok(&cmd).await?;
        let mut uids = Vec::new();
        for line in &lines {
            // 格式: * SEARCH uid1 uid2 uid3 ...
            if let Some(rest) = line.strip_prefix("* SEARCH") {
                for part in rest.split_whitespace() {
                    if let Ok(uid) = part.parse::<u32>() {
                        uids.push(uid);
                    }
                }
            }
        }
        Ok(uids)
    }

    /// UID FETCH 单封邮件的原始 RFC822 body — 手动解析 IMAP literal
    ///
    /// IMAP FETCH 响应格式:
    /// ```text
    /// * N FETCH (UID xxx RFC822 {size}\r\n
    /// <exactly `size` bytes of literal data>
    /// RFC822.SIZE yyy)\r\n
    /// Axxxx OK UID FETCH Completed\r\n
    /// ```
    async fn uid_fetch_raw(&mut self, uid: u32) -> std::result::Result<Option<Vec<u8>>, FetchError> {
        let tag = self.next_tag();
        let cmd = format!("{} UID FETCH {} (UID RFC822 RFC822.SIZE)\r\n", tag, uid);
        self.writer
            .write_all(cmd.as_bytes())
            .await
            .map_err(|e| FetchError::Connection(format!("write failed: {}", e)))?;
        self.writer
            .flush()
            .await
            .map_err(|e| FetchError::Connection(format!("flush failed: {}", e)))?;

        let mut body: Option<Vec<u8>> = None;

        loop {
            let line = self.read_line().await.map_err(|e| {
                FetchError::Connection(format!("read_line failed: {}", e))
            })?;

            // 标签完成行
            if line.starts_with(&tag) {
                let parts: Vec<&str> = line.splitn(3, ' ').collect();
                if parts.len() >= 2 && parts[1] == "OK" {
                    return Ok(body);
                } else {
                    return Err(FetchError::Connection(format!("FETCH failed: {}", line)));
                }
            }

            // 非标签行，查找 literal 标记 {size}
            if let Some(literal_size) = Self::extract_literal_size(&line) {
                // 读取恰好 literal_size 字节的原始数据
                let mut buf = vec![0u8; literal_size];
                self.reader.read_exact(&mut buf).await.map_err(|e| {
                    FetchError::Connection(format!(
                        "Failed to read {} bytes literal: {}",
                        literal_size, e
                    ))
                })?;
                body = Some(buf);

                // literal 后面还有 closing ")\r\n" 或 " RFC822.SIZE yyy)\r\n"
                // 这会在下一次 read_line 中被读取（作为非标签行）
            }
            // 其他非标签行（如 FLAGS、MODSEQ 等）直接忽略
        }
    }

    /// 从 IMAP 响应行中提取 literal 大小
    /// 例如 `* 1 FETCH (UID 12345 RFC822 {48872}` → Some(48872)
    fn extract_literal_size(line: &str) -> Option<usize> {
        // 查找末尾的 {数字} 模式
        if let Some(open) = line.rfind('{') {
            if let Some(close) = line.rfind('}') {
                if close > open {
                    if let Ok(size) = line[open + 1..close].parse::<usize>() {
                        return Some(size);
                    }
                }
            }
        }
        None
    }

    /// LOGOUT 命令（尽力而为，不报错）
    async fn logout(&mut self) {
        let _ = self.send_command("LOGOUT").await;
    }
}

/// 邮件采集器 — 通过 IMAP 协议拉取并解析邮件
pub struct MailIngester;

impl MailIngester {
    /// 连接 IMAP 服务器并拉取邮件
    pub async fn fetch_emails(config: &ImapConfig) -> Result<MailFetchResult> {
        info!(
            "Connecting to IMAP server: {}:{} (TLS={}, mailbox={})",
            config.host, config.port, config.use_tls, config.mailbox
        );

        if config.use_tls {
            Self::fetch_emails_tls(config).await
        } else {
            Self::fetch_emails_plain(config).await
        }
    }

    /// 连接超时时间
    const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
    /// 单步操作超时时间
    const OP_TIMEOUT: Duration = Duration::from_secs(15);
    /// 单封邮件 FETCH 超时
    const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
    /// 连接断裂后最大重连次数
    const MAX_RECONNECTS: usize = 3;

    // =============================================
    //  TLS 连接
    // =============================================

    /// 建立 TLS IMAP 连接
    async fn create_session_tls(config: &ImapConfig) -> Result<RawImapSession<tokio_native_tls::TlsStream<tokio::net::TcpStream>>> {
        let tls_connector = native_tls::TlsConnector::new()
            .with_context(|| "Failed to create TLS connector")?;
        let tls_connector = tokio_native_tls::TlsConnector::from(tls_connector);

        let tcp = tokio::time::timeout(
            Self::CONNECT_TIMEOUT,
            tokio::net::TcpStream::connect((config.host.as_str(), config.port)),
        )
        .await
        .map_err(|_| anyhow::anyhow!("TCP connect timeout"))?
        .with_context(|| format!("Failed to connect to {}:{}", config.host, config.port))?;

        let tls_stream = tokio::time::timeout(
            Self::OP_TIMEOUT,
            tls_connector.connect(&config.host, tcp),
        )
        .await
        .map_err(|_| anyhow::anyhow!("TLS handshake timeout"))?
        .with_context(|| format!("TLS handshake failed with {}", config.host))?;

        let mut session = RawImapSession::new(tls_stream);

        // 读取 greeting
        let greeting = tokio::time::timeout(Self::OP_TIMEOUT, session.read_greeting())
            .await
            .map_err(|_| anyhow::anyhow!("IMAP greeting timeout"))??;
        info!("IMAP greeting: {}", truncate_str(&greeting, 80));

        // 登录
        tokio::time::timeout(Self::OP_TIMEOUT, session.login(&config.username, &config.password))
            .await
            .map_err(|_| anyhow::anyhow!("IMAP login timeout"))??;
        info!("IMAP login OK: {}", config.username);

        // 选择邮箱
        let exists = tokio::time::timeout(Self::OP_TIMEOUT, session.select(&config.mailbox))
            .await
            .map_err(|_| anyhow::anyhow!("SELECT timeout"))??;
        info!("Mailbox '{}' selected: {} messages", config.mailbox, exists);

        Ok(session)
    }

    /// TLS 方式邮件采集
    async fn fetch_emails_tls(config: &ImapConfig) -> Result<MailFetchResult> {
        let mut session = Self::create_session_tls(config).await?;

        // 搜索 UID
        let uid_list = tokio::time::timeout(Self::OP_TIMEOUT, session.uid_search(&config.search_query))
            .await
            .map_err(|_| anyhow::anyhow!("UID SEARCH timeout"))??;

        let total_found = uid_list.len();
        info!("Search '{}' found {} messages", config.search_query, total_found);

        if total_found == 0 {
            session.logout().await;
            return Ok(MailFetchResult {
                emails: vec![],
                mailbox: config.mailbox.clone(),
                total_found: 0,
                parsed_count: 0,
                failed_count: 0,
            });
        }

        // 取最近 N 封
        let fetch_count = (config.max_emails as usize).min(total_found);
        let uids_to_fetch: Vec<u32> = uid_list.into_iter().rev().take(fetch_count).collect();

        let uid_preview: String = uids_to_fetch.iter().take(10).map(|u| u.to_string()).collect::<Vec<_>>().join(",");
        info!("Will fetch {} of {} emails (UIDs: {}{})", fetch_count, total_found, uid_preview, if fetch_count > 10 { "..." } else { "" });

        // 逐个 FETCH + 重连
        let mut emails = Vec::new();
        let mut failed_count: usize = 0;
        let mut reconnect_count: usize = 0;
        let mut need_reconnect = false;

        for (i, uid) in uids_to_fetch.iter().enumerate() {
            if need_reconnect {
                if reconnect_count >= Self::MAX_RECONNECTS {
                    warn!("Max reconnect limit ({}) reached, skipping remaining {} UIDs", Self::MAX_RECONNECTS, uids_to_fetch.len() - i);
                    failed_count += uids_to_fetch.len() - i;
                    break;
                }
                info!("Reconnecting IMAP TLS (attempt {})...", reconnect_count + 1);
                match Self::create_session_tls(config).await {
                    Ok(new_session) => {
                        session = new_session;
                        reconnect_count += 1;
                        need_reconnect = false;
                        info!("IMAP reconnected successfully");
                    }
                    Err(e) => {
                        error!("IMAP reconnect failed: {:#}, skipping remaining {} UIDs", e, uids_to_fetch.len() - i);
                        failed_count += uids_to_fetch.len() - i;
                        break;
                    }
                }
            }

            match tokio::time::timeout(Self::FETCH_TIMEOUT, session.uid_fetch_raw(*uid)).await {
                Ok(Ok(Some(raw_body))) => {
                    match Self::parse_raw_email(&raw_body, *uid) {
                        Ok(parsed) => {
                            info!("[{}/{}] UID {} OK: \"{}\" ({}B)", i + 1, uids_to_fetch.len(), uid, truncate_str(&parsed.subject, 40), parsed.raw_size);
                            emails.push(parsed);
                        }
                        Err(e) => {
                            warn!("[{}/{}] UID {} parse error (skipping): {}", i + 1, uids_to_fetch.len(), uid, e);
                            failed_count += 1;
                        }
                    }
                }
                Ok(Ok(None)) => {
                    warn!("[{}/{}] UID {} — no body in FETCH response", i + 1, uids_to_fetch.len(), uid);
                    failed_count += 1;
                }
                Ok(Err(FetchError::Connection(e))) => {
                    warn!("[{}/{}] UID {} connection error: {}, will reconnect", i + 1, uids_to_fetch.len(), uid, e);
                    failed_count += 1;
                    need_reconnect = true;
                }
                Err(_) => {
                    warn!("[{}/{}] UID {} FETCH timeout ({}s), will reconnect", i + 1, uids_to_fetch.len(), uid, Self::FETCH_TIMEOUT.as_secs());
                    failed_count += 1;
                    need_reconnect = true;
                }
            }
        }

        session.logout().await;

        let parsed_count = emails.len();
        info!(
            "Mail fetch complete: {} parsed, {} failed (fetched {}, total in mailbox {})",
            parsed_count, failed_count, uids_to_fetch.len(), total_found
        );

        Ok(MailFetchResult {
            emails,
            mailbox: config.mailbox.clone(),
            total_found,
            parsed_count,
            failed_count,
        })
    }

    // =============================================
    //  非 TLS 连接
    // =============================================

    /// 建立非 TLS IMAP 连接
    async fn create_session_plain(config: &ImapConfig) -> Result<RawImapSession<tokio::net::TcpStream>> {
        let tcp = tokio::time::timeout(
            Self::CONNECT_TIMEOUT,
            tokio::net::TcpStream::connect((config.host.as_str(), config.port)),
        )
        .await
        .map_err(|_| anyhow::anyhow!("TCP connect timeout"))?
        .with_context(|| format!("Failed to connect to {}:{}", config.host, config.port))?;

        let mut session = RawImapSession::new(tcp);

        let greeting = tokio::time::timeout(Self::OP_TIMEOUT, session.read_greeting())
            .await
            .map_err(|_| anyhow::anyhow!("IMAP greeting timeout"))??;
        info!("IMAP greeting: {}", truncate_str(&greeting, 80));

        tokio::time::timeout(Self::OP_TIMEOUT, session.login(&config.username, &config.password))
            .await
            .map_err(|_| anyhow::anyhow!("IMAP login timeout"))??;
        info!("IMAP login OK: {}", config.username);

        let exists = tokio::time::timeout(Self::OP_TIMEOUT, session.select(&config.mailbox))
            .await
            .map_err(|_| anyhow::anyhow!("SELECT timeout"))??;
        info!("Mailbox '{}' selected: {} messages", config.mailbox, exists);

        Ok(session)
    }

    /// 非 TLS 方式邮件采集
    async fn fetch_emails_plain(config: &ImapConfig) -> Result<MailFetchResult> {
        let mut session = Self::create_session_plain(config).await?;

        let uid_list = tokio::time::timeout(Self::OP_TIMEOUT, session.uid_search(&config.search_query))
            .await
            .map_err(|_| anyhow::anyhow!("UID SEARCH timeout"))??;

        let total_found = uid_list.len();
        info!("Search '{}' found {} messages", config.search_query, total_found);

        if total_found == 0 {
            session.logout().await;
            return Ok(MailFetchResult {
                emails: vec![],
                mailbox: config.mailbox.clone(),
                total_found: 0,
                parsed_count: 0,
                failed_count: 0,
            });
        }

        let fetch_count = (config.max_emails as usize).min(total_found);
        let uids_to_fetch: Vec<u32> = uid_list.into_iter().rev().take(fetch_count).collect();

        let uid_preview: String = uids_to_fetch.iter().take(10).map(|u| u.to_string()).collect::<Vec<_>>().join(",");
        info!("Will fetch {} of {} emails (UIDs: {}{})", fetch_count, total_found, uid_preview, if fetch_count > 10 { "..." } else { "" });

        // 逐个 FETCH + 重连
        let mut emails = Vec::new();
        let mut failed_count: usize = 0;
        let mut reconnect_count: usize = 0;
        let mut need_reconnect = false;

        for (i, uid) in uids_to_fetch.iter().enumerate() {
            if need_reconnect {
                if reconnect_count >= Self::MAX_RECONNECTS {
                    warn!("Max reconnect limit ({}) reached, skipping remaining {} UIDs", Self::MAX_RECONNECTS, uids_to_fetch.len() - i);
                    failed_count += uids_to_fetch.len() - i;
                    break;
                }
                info!("Reconnecting IMAP plain (attempt {})...", reconnect_count + 1);
                match Self::create_session_plain(config).await {
                    Ok(new_session) => {
                        session = new_session;
                        reconnect_count += 1;
                        need_reconnect = false;
                        info!("IMAP reconnected successfully");
                    }
                    Err(e) => {
                        error!("IMAP reconnect failed: {:#}, skipping remaining {} UIDs", e, uids_to_fetch.len() - i);
                        failed_count += uids_to_fetch.len() - i;
                        break;
                    }
                }
            }

            match tokio::time::timeout(Self::FETCH_TIMEOUT, session.uid_fetch_raw(*uid)).await {
                Ok(Ok(Some(raw_body))) => {
                    match Self::parse_raw_email(&raw_body, *uid) {
                        Ok(parsed) => {
                            info!("[{}/{}] UID {} OK: \"{}\" ({}B)", i + 1, uids_to_fetch.len(), uid, truncate_str(&parsed.subject, 40), parsed.raw_size);
                            emails.push(parsed);
                        }
                        Err(e) => {
                            warn!("[{}/{}] UID {} parse error (skipping): {}", i + 1, uids_to_fetch.len(), uid, e);
                            failed_count += 1;
                        }
                    }
                }
                Ok(Ok(None)) => {
                    warn!("[{}/{}] UID {} — no body in FETCH response", i + 1, uids_to_fetch.len(), uid);
                    failed_count += 1;
                }
                Ok(Err(FetchError::Connection(e))) => {
                    warn!("[{}/{}] UID {} connection error: {}, will reconnect", i + 1, uids_to_fetch.len(), uid, e);
                    failed_count += 1;
                    need_reconnect = true;
                }
                Err(_) => {
                    warn!("[{}/{}] UID {} FETCH timeout ({}s), will reconnect", i + 1, uids_to_fetch.len(), uid, Self::FETCH_TIMEOUT.as_secs());
                    failed_count += 1;
                    need_reconnect = true;
                }
            }
        }

        session.logout().await;

        let parsed_count = emails.len();
        info!(
            "Mail fetch complete: {} parsed, {} failed (fetched {}, total in mailbox {})",
            parsed_count, failed_count, uids_to_fetch.len(), total_found
        );

        Ok(MailFetchResult {
            emails,
            mailbox: config.mailbox.clone(),
            total_found,
            parsed_count,
            failed_count,
        })
    }

    // =============================================
    //  邮件解析（纯内存操作，不依赖 IMAP 连接）
    // =============================================

    /// 解析原始 RFC822 邮件数据
    fn parse_raw_email(raw_body: &[u8], uid: u32) -> Result<ParsedEmail> {
        let raw_size = raw_body.len();
        let parsed = mailparse::parse_mail(raw_body)
            .with_context(|| "Failed to parse MIME message")?;

        // 提取 headers
        let headers = &parsed.headers;
        let from = Self::get_header(headers, "From");
        let to = Self::get_header(headers, "To");
        let subject = Self::get_header(headers, "Subject");
        let date = Self::get_header(headers, "Date");
        let message_id = Self::get_header(headers, "Message-ID")
            .trim_matches(|c| c == '<' || c == '>')
            .to_string();

        // 使用 UID 作为 fallback ID
        let message_id = if message_id.is_empty() {
            format!("uid-{}", uid)
        } else {
            message_id
        };

        // 提取正文 (优先纯文本，其次从 HTML 中提取)
        let body_text = Self::extract_body_text(&parsed);
        let body_length = body_text.len();

        // 提取附件文件名
        let attachments = Self::extract_attachment_names(&parsed);

        Ok(ParsedEmail {
            message_id,
            from,
            to,
            subject,
            date,
            body_text,
            body_length,
            attachments,
            raw_size,
        })
    }

    /// 从 headers 中获取指定字段值
    fn get_header(headers: &[mailparse::MailHeader], name: &str) -> String {
        headers
            .iter()
            .find(|h| h.get_key().eq_ignore_ascii_case(name))
            .map(|h| h.get_value())
            .unwrap_or_default()
    }

    /// 递归提取邮件正文文本
    fn extract_body_text(mail: &mailparse::ParsedMail) -> String {
        // 如果是多部分邮件，递归查找
        if !mail.subparts.is_empty() {
            // 优先找 text/plain
            for part in &mail.subparts {
                let ct = part.ctype.mimetype.to_lowercase();
                if ct == "text/plain" {
                    if let Ok(body) = part.get_body() {
                        let body = body.trim().to_string();
                        if !body.is_empty() {
                            return body;
                        }
                    }
                }
            }

            // 没有 text/plain，找 text/html 并简单剥离标签
            for part in &mail.subparts {
                let ct = part.ctype.mimetype.to_lowercase();
                if ct == "text/html" {
                    if let Ok(html) = part.get_body() {
                        return Self::strip_html_tags(&html);
                    }
                }
            }

            // 递归查找 multipart 子部分
            for part in &mail.subparts {
                let text = Self::extract_body_text(part);
                if !text.is_empty() {
                    return text;
                }
            }
        }

        // 单部分邮件
        let ct = mail.ctype.mimetype.to_lowercase();
        if ct == "text/plain" || ct.starts_with("text/") {
            if let Ok(body) = mail.get_body() {
                return body.trim().to_string();
            }
        }

        String::new()
    }

    /// 简单的 HTML 标签剥离（不依赖额外 crate）
    fn strip_html_tags(html: &str) -> String {
        let mut result = String::with_capacity(html.len());
        let mut in_tag = false;
        let mut last_was_space = false;

        for ch in html.chars() {
            match ch {
                '<' => in_tag = true,
                '>' => {
                    in_tag = false;
                    // 块级标签后加换行
                    if !last_was_space {
                        result.push(' ');
                        last_was_space = true;
                    }
                }
                _ if !in_tag => {
                    if ch.is_whitespace() {
                        if !last_was_space {
                            result.push(' ');
                            last_was_space = true;
                        }
                    } else {
                        result.push(ch);
                        last_was_space = false;
                    }
                }
                _ => {}
            }
        }

        // 解码常见 HTML 实体
        result
            .replace("&nbsp;", " ")
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .trim()
            .to_string()
    }

    /// 提取附件文件名
    fn extract_attachment_names(mail: &mailparse::ParsedMail) -> Vec<String> {
        let mut names = Vec::new();
        Self::collect_attachments(mail, &mut names);
        names
    }

    /// 递归收集附件名
    fn collect_attachments(mail: &mailparse::ParsedMail, names: &mut Vec<String>) {
        // 检查 Content-Disposition
        let disposition = mail
            .headers
            .iter()
            .find(|h| h.get_key().eq_ignore_ascii_case("Content-Disposition"))
            .map(|h| h.get_value())
            .unwrap_or_default();

        if disposition.to_lowercase().starts_with("attachment") {
            // 尝试从 Content-Disposition 提取 filename
            if let Some(name) = Self::extract_filename_from_disposition(&disposition) {
                names.push(name);
            } else if let Some(name) = &mail.ctype.params.get("name") {
                names.push(name.to_string());
            }
        }

        for part in &mail.subparts {
            Self::collect_attachments(part, names);
        }
    }

    /// 从 Content-Disposition header 提取 filename
    fn extract_filename_from_disposition(disposition: &str) -> Option<String> {
        // 解析 filename="xxx" 或 filename*=UTF-8''xxx
        for part in disposition.split(';') {
            let part = part.trim();
            if part.to_lowercase().starts_with("filename=") {
                let value = part[9..].trim().trim_matches('"');
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
            if part.to_lowercase().starts_with("filename*=") {
                // RFC 5987 编码: filename*=UTF-8''encoded_name
                let value = part[10..].trim();
                if let Some(pos) = value.find("''") {
                    let encoded = &value[pos + 2..];
                    // URL decode
                    let decoded = urlish_decode(encoded);
                    if !decoded.is_empty() {
                        return Some(decoded);
                    }
                }
            }
        }
        None
    }

    /// 将 ParsedEmail 转换为用于向量化的文本
    /// 格式：主题 + 发件人 + 正文（方便语义搜索）
    pub fn email_to_searchable_text(email: &ParsedEmail) -> String {
        let mut parts = Vec::new();

        if !email.subject.is_empty() {
            parts.push(format!("主题: {}", email.subject));
        }
        if !email.from.is_empty() {
            parts.push(format!("发件人: {}", email.from));
        }
        if !email.date.is_empty() {
            parts.push(format!("日期: {}", email.date));
        }
        if !email.body_text.is_empty() {
            parts.push(email.body_text.clone());
        }

        parts.join("\n\n")
    }

    /// 创建邮件数据源元数据
    pub fn create_metadata(
        source_name: &str,
        email_count: u64,
    ) -> DataSourceMeta {
        DataSourceMeta::new(
            source_name.to_string(),
            DataSourceType::Email,
            String::new(), // 邮件没有本地文件路径
            TableSchema {
                table_name: source_name.to_string(),
                columns: vec![
                    ColumnSchema {
                        name: "message_id".to_string(),
                        data_type: "Utf8".to_string(),
                        nullable: false,
                    },
                    ColumnSchema {
                        name: "from".to_string(),
                        data_type: "Utf8".to_string(),
                        nullable: false,
                    },
                    ColumnSchema {
                        name: "to".to_string(),
                        data_type: "Utf8".to_string(),
                        nullable: false,
                    },
                    ColumnSchema {
                        name: "subject".to_string(),
                        data_type: "Utf8".to_string(),
                        nullable: false,
                    },
                    ColumnSchema {
                        name: "date".to_string(),
                        data_type: "Utf8".to_string(),
                        nullable: false,
                    },
                    ColumnSchema {
                        name: "body_text".to_string(),
                        data_type: "Utf8".to_string(),
                        nullable: false,
                    },
                ],
            },
            email_count,
            0, // 邮件没有固定文件大小
        )
    }
}

/// FETCH 操作的错误类型
/// 连接错误意味着 session 不可用，需要重连
enum FetchError {
    /// 连接级别错误（TCP 断开、写入失败、读取超时），session 已不可用
    Connection(String),
}

/// 截断字符串到指定长度（按字符计，避免截断 UTF-8）
fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let truncated: String = s.chars().take(max_chars).collect();
        format!("{}...", truncated)
    }
}

/// 简单的 URL percent-decode (不引入额外依赖)
fn urlish_decode(input: &str) -> String {
    let mut result = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(
                std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""),
                16,
            ) {
                result.push(byte);
                i += 3;
                continue;
            }
        }
        result.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(result).unwrap_or_else(|_| input.to_string())
}
