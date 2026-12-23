//! The databases a query reaches: each connected through the computer (`Os::tcp_connect`, so a test's played
//! computer reaches none but its own), the query run with its parameters, and its results read as JSON values.
//! A read runs in a transaction that's rolled back.

use super::{Ask, ResultSet, Target};
use serde_json::{Value, json};
use std::sync::Arc;

/// How long connecting may take.
const CONNECT: std::time::Duration = std::time::Duration::from_secs(15);

/// Runs `ask` against `target`.
pub(crate) async fn run(os: Arc<dyn crate::os::Os>, target: Target, ask: Ask) -> Result<Vec<ResultSet>, String> {
    match target.kind.as_str() {
        "postgres" => postgres(os, &target, &ask).await,
        "sqlserver" => sql_server(os, &target, &ask).await,
        "mysql" => mysql(os, &target, &ask).await,
        "sqlite" => {
            let deadline = ask.timeout;
            tokio::task::spawn_blocking(move || sqlite(&target, &ask, deadline)).await.map_err(|err| err.to_string())?
        }
        "surrealdb" => surreal(os, &target, &ask).await,
        other => Err(format!("{other} isn't a kind of database Task Proxy reaches.")),
    }
}

/// A connection's tables and columns.
pub(crate) async fn schema(os: Arc<dyn crate::os::Os>, target: Target) -> Result<Value, String> {
    let sql = match target.kind.as_str() {
        "postgres" => "SELECT table_schema || '.' || table_name, column_name, data_type FROM information_schema.columns WHERE table_schema NOT IN ('pg_catalog', 'information_schema') ORDER BY table_schema, table_name, ordinal_position",
        "sqlserver" => "SELECT TABLE_SCHEMA + '.' + TABLE_NAME, COLUMN_NAME, DATA_TYPE FROM INFORMATION_SCHEMA.COLUMNS ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION",
        "mysql" => "SELECT TABLE_NAME, COLUMN_NAME, DATA_TYPE FROM INFORMATION_SCHEMA.COLUMNS WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME, ORDINAL_POSITION",
        "sqlite" => "SELECT m.name, p.name, p.type FROM sqlite_master m JOIN pragma_table_info(m.name) p WHERE m.type IN ('table', 'view') AND m.name NOT LIKE 'sqlite_%' ORDER BY m.name, p.cid",
        "surrealdb" => return surreal_schema(os, &target).await,
        other => return Err(format!("{other} isn't a kind of database Task Proxy reaches.")),
    };
    let sets = run(os, target, Ask { sql: sql.to_string(), params: Vec::new(), read_only: true, rows: super::MOST_ROWS, timeout: super::TIMEOUT }).await?;
    let text = |v: &Value| v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
    let rows = sets.into_iter().flat_map(|s| s.rows).filter(|r| r.len() >= 3).map(|r| (text(&r[0]), text(&r[1]), text(&r[2]))).collect();
    Ok(super::tables_of(rows))
}

/// Rows kept: once `most` are, the rest are counted out.
struct Keeper {
    set: ResultSet,
    most: usize,
}

impl Keeper {
    fn new(columns: Vec<String>, most: usize) -> Keeper {
        Keeper { set: ResultSet { columns, ..ResultSet::default() }, most }
    }

    fn push(&mut self, row: impl FnOnce() -> Vec<Value>) {
        if self.set.rows.len() < self.most {
            self.set.rows.push(row());
        } else {
            self.set.truncated = true;
        }
    }
}

/// Bytes shown: as text when they are, else their size.
fn bytes_value(bytes: &[u8]) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(text) => Value::String(text.to_string()),
        Err(_) => Value::String(format!("({} bytes)", bytes.len())),
    }
}

/// A number as JSON, a float that JSON can't hold as text.
fn float(f: f64) -> Value {
    serde_json::Number::from_f64(f).map(Value::Number).unwrap_or_else(|| Value::String(f.to_string()))
}

/// The certificates TLS trusts: the system's, or with `trust_cert` any.
fn tls_config(trust_cert: bool) -> Result<rustls::ClientConfig, String> {
    // (The app's own crypto, named: not whichever provider the process has installed, 2026-12-11)
    let builder = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|err| format!("TLS couldn't be set up: {err}"))?;
    if trust_cert {
        return Ok(builder.dangerous().with_custom_certificate_verifier(Arc::new(AnyCert)).with_no_client_auth());
    }
    let mut roots = rustls::RootCertStore::empty();
    for cert in rustls_native_certs::load_native_certs().certs {
        let _ = roots.add(cert);
    }
    Ok(builder.with_root_certificates(roots).with_no_client_auth())
}

/// A certificate verifier taking any certificate, for a connection set to trust its server's own: the signatures are
/// still checked.
#[derive(Debug)]
struct AnyCert;

impl rustls::client::danger::ServerCertVerifier for AnyCert {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &rustls::pki_types::CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &rustls::crypto::aws_lc_rs::default_provider().signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &rustls::pki_types::CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &rustls::crypto::aws_lc_rs::default_provider().signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::aws_lc_rs::default_provider().signature_verification_algorithms.supported_schemes()
    }
}

/// The first error in `err`'s chain of causes that's a `T`.
fn cause<'a, T: std::error::Error + 'static>(err: &'a (dyn std::error::Error + 'static)) -> Option<&'a T> {
    let mut at = Some(err);
    while let Some(err) = at {
        if let Some(found) = err.downcast_ref::<T>() {
            return Some(found);
        }
        // (An I/O error gives the cause of what it holds, not what it holds)
        at = match err.downcast_ref::<std::io::Error>().and_then(std::io::Error::get_ref) {
            Some(held) => Some(held),
            None => err.source(),
        };
    }
    None
}

/// What to do about a certificate that's refused.
const CERTIFICATE_ADVICE: &str = "Fix the certificate on the server. Or, if you know this server is yours, choose Edit and turn on Trust the server's own certificate, which takes any certificate.";

/// Why a server's certificate was refused, and what to do, for a connection to `host`.
fn certificate_refused(err: &rustls::CertificateError, host: &str) -> String {
    use rustls::CertificateError as C;
    let day = |time: &rustls::pki_types::UnixTime| i64::try_from(time.as_secs()).ok().and_then(|s| chrono::DateTime::from_timestamp(s, 0)).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
    let why = match err {
        C::Expired => String::from("has expired"),
        C::ExpiredContext { not_after, .. } => format!("expired on {}", day(not_after)),
        C::NotValidYet => String::from("isn't valid yet"),
        C::NotValidYetContext { not_before, .. } => format!("isn't valid until {}", day(not_before)),
        C::UnknownIssuer => String::from("isn't from an issuer this computer trusts (the server made it itself, or doesn't send its issuer's certificate with it)"),
        C::NotValidForName => format!("isn't for {host}"),
        C::NotValidForNameContext { presented, .. } => {
            // (Each as `DnsName("db.example.com")`)
            let names: Vec<&str> = presented.iter().map(|n| n.split('"').nth(1).unwrap_or(n)).collect();
            if names.is_empty() { format!("isn't for {host}") } else { format!("is for {}, not {host}", names.join(", ")) }
        }
        other => return format!("the server's certificate was refused: {other}. {CERTIFICATE_ADVICE}"),
    };
    format!("the server's certificate {why}. {CERTIFICATE_ADVICE}")
}

/// Why `err` came of connecting to `host`: what's wrong with its certificate, else the error with each of its causes
/// (the drivers' own text may leave them out, as PostgreSQL's "error performing TLS handshake", 2026-12-15).
pub(crate) fn why(err: &(dyn std::error::Error + 'static), host: &str) -> String {
    if let Some(rustls::Error::InvalidCertificate(refused)) = cause::<rustls::Error>(err) {
        return certificate_refused(refused, host);
    }
    crate::common::with_causes(err)
}

/// Why PostgreSQL failed: the server's own message when it gave one (a wrong password), else `why`.
fn pg_why(err: &tokio_postgres::Error, host: &str) -> String {
    err.as_db_error().map_or_else(|| why(err, host), |db| db.message().to_string())
}

// --- PostgreSQL ------------------------------------------------------------------------------------------------

/// A parameter sent as text, which PostgreSQL reads as the type it needs there.
#[derive(Debug)]
struct TextParam(String);

impl tokio_postgres::types::ToSql for TextParam {
    fn to_sql(&self, _: &tokio_postgres::types::Type, out: &mut bytes::BytesMut) -> Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>> {
        out.extend_from_slice(self.0.as_bytes());
        Ok(tokio_postgres::types::IsNull::No)
    }

    fn accepts(_: &tokio_postgres::types::Type) -> bool {
        true
    }

    fn encode_format(&self, _: &tokio_postgres::types::Type) -> tokio_postgres::types::Format {
        tokio_postgres::types::Format::Text
    }

    tokio_postgres::types::to_sql_checked!();
}

/// A value of a type not read otherwise: its bytes.
struct Raw(Vec<u8>);

impl<'a> tokio_postgres::types::FromSql<'a> for Raw {
    fn from_sql(_: &tokio_postgres::types::Type, raw: &'a [u8]) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(Raw(raw.to_vec()))
    }

    fn accepts(_: &tokio_postgres::types::Type) -> bool {
        true
    }
}

/// Which columns are booleans, for each statement of `sql` that answers with rows: its column names, and whether each
/// is a boolean. A query run as text has `t` and `f` for them, and no types (2026-12-19: true and false showed as `t`
/// and `f`), so each statement is described first, never run. One that can't be (a table an earlier statement makes)
/// is left out. In a transaction, each is described in a savepoint, as a statement refused would end the transaction.
async fn pg_column_types(client: &tokio_postgres::Client, sql: &str, in_transaction: bool) -> std::collections::VecDeque<(Vec<String>, Vec<bool>)> {
    let mut all = std::collections::VecDeque::new();
    for statement in super::row_statements(sql) {
        if in_transaction && client.batch_execute("SAVEPOINT task_proxy_types").await.is_err() {
            break;
        }
        let described = client.prepare(&statement).await;
        if in_transaction {
            let undo = if described.is_ok() { "RELEASE SAVEPOINT task_proxy_types" } else { "ROLLBACK TO SAVEPOINT task_proxy_types" };
            if client.batch_execute(undo).await.is_err() {
                break;
            }
        }
        if let Ok(described) = described {
            let columns = described.columns();
            all.push_back((columns.iter().map(|c| c.name().to_string()).collect(), columns.iter().map(|c| *c.type_() == tokio_postgres::types::Type::BOOL).collect()));
        }
    }
    all
}

/// Which of a result's columns are booleans, from the next described statement with the same column names (any
/// before it are statements that answered with none), or none known.
fn take_types(types: &mut std::collections::VecDeque<(Vec<String>, Vec<bool>)>, names: &[String]) -> Vec<bool> {
    match types.iter().position(|(known, _)| known.as_slice() == names) {
        Some(at) => {
            types.drain(..at);
            types.pop_front().map(|(_, bools)| bools).unwrap_or_default()
        }
        None => Vec::new(),
    }
}

/// A value PostgreSQL sent as text: a boolean column's `t` and `f` as true and false.
fn pg_text_value(text: Option<&str>, boolean: bool) -> Value {
    match (text, boolean) {
        (None, _) => Value::Null,
        (Some("t"), true) => Value::Bool(true),
        (Some("f"), true) => Value::Bool(false),
        (Some(text), _) => json!(text),
    }
}

/// Column `i` of a PostgreSQL row, by its type.
fn pg_value(row: &tokio_postgres::Row, i: usize) -> Value {
    use tokio_postgres::types::Type;
    fn get<'a, T: tokio_postgres::types::FromSql<'a>>(row: &'a tokio_postgres::Row, i: usize, f: impl Fn(T) -> Value) -> Value {
        match row.try_get::<_, Option<T>>(i) {
            Ok(Some(v)) => f(v),
            Ok(None) => Value::Null,
            Err(err) => Value::String(format!("({err})")),
        }
    }
    let kind = row.columns()[i].type_().clone();
    match kind {
        Type::BOOL => get(row, i, |v: bool| json!(v)),
        Type::INT2 => get(row, i, |v: i16| json!(v)),
        Type::INT4 => get(row, i, |v: i32| json!(v)),
        Type::INT8 => get(row, i, |v: i64| json!(v)),
        Type::OID => get(row, i, |v: u32| json!(v)),
        Type::FLOAT4 => get(row, i, |v: f32| float(v as f64)),
        Type::FLOAT8 => get(row, i, float),
        Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME | Type::UNKNOWN => get(row, i, |v: String| json!(v)),
        Type::JSON | Type::JSONB => get(row, i, |v: Value| v),
        Type::UUID => get(row, i, |v: uuid::Uuid| json!(v.to_string())),
        Type::TIMESTAMP => get(row, i, |v: chrono::NaiveDateTime| json!(v.to_string())),
        Type::TIMESTAMPTZ => get(row, i, |v: chrono::DateTime<chrono::Utc>| json!(v.to_rfc3339())),
        Type::DATE => get(row, i, |v: chrono::NaiveDate| json!(v.to_string())),
        Type::TIME => get(row, i, |v: chrono::NaiveTime| json!(v.to_string())),
        // avg(), sum() of bigints, round(), and money-like columns are numeric; intervals come from subtracting times.
        Type::NUMERIC => get(row, i, |v: Raw| pg_numeric(&v.0).map_or_else(|| json!("(numeric)"), |n| json!(n))),
        Type::INTERVAL => get(row, i, |v: Raw| pg_interval(&v.0).map_or_else(|| json!("(interval)"), |n| json!(n))),
        other => get(row, i, |v: Raw| match std::str::from_utf8(&v.0) {
            Ok(text) if !text.contains('\0') => json!(text),
            _ => json!(format!("({}, {} bytes)", other.name(), v.0.len())),
        }),
    }
}

/// A PostgreSQL numeric as its exact decimal text, from its binary form: digit count, weight, sign, and display scale,
/// each 16 bits, then the digits in base 10000, the first of them at 10000^weight.
fn pg_numeric(raw: &[u8]) -> Option<String> {
    let word = |at: usize| raw.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let (count, weight, sign, scale) = (word(0)? as usize, word(2)? as i16 as i32, word(4)?, word(6)? as usize);
    match sign {
        0xC000 => return Some("NaN".into()),
        0xD000 => return Some("Infinity".into()),
        0xF000 => return Some("-Infinity".into()),
        0x0000 | 0x4000 => {}
        _ => return None,
    }
    let digits = (0..count).map(|k| word(8 + 2 * k)).collect::<Option<Vec<u16>>>()?;
    let digit = |group: i32| if group < 0 { 0 } else { digits.get(group as usize).copied().unwrap_or(0) };
    let mut text = String::new();
    if weight < 0 {
        text.push('0');
    } else {
        text.push_str(&digit(0).to_string());
        for group in 1..=weight {
            text.push_str(&format!("{:04}", digit(group)));
        }
    }
    if scale > 0 {
        let mut fraction = String::new();
        let mut group = weight + 1;
        while fraction.len() < scale {
            fraction.push_str(&format!("{:04}", digit(group)));
            group += 1;
        }
        fraction.truncate(scale);
        text.push('.');
        text.push_str(&fraction);
    }
    if sign == 0x4000 && text.chars().any(|c| c.is_ascii_digit() && c != '0') {
        text.insert(0, '-');
    }
    Some(text)
}

/// A PostgreSQL interval as PostgreSQL writes it (`1 mon 2 days 03:04:05.5`), from its binary form: microseconds (64
/// bits), then days and months (32 bits each).
fn pg_interval(raw: &[u8]) -> Option<String> {
    let micros = i64::from_be_bytes(raw.get(0..8)?.try_into().ok()?);
    let days = i32::from_be_bytes(raw.get(8..12)?.try_into().ok()?);
    let months = i32::from_be_bytes(raw.get(12..16)?.try_into().ok()?);
    let mut parts = Vec::new();
    let (years, months) = (months / 12, months % 12);
    let unit = |n: i32, one: &str, many: &str| format!("{n} {}", if n == 1 || n == -1 { one } else { many });
    if years != 0 {
        parts.push(unit(years, "year", "years"));
    }
    if months != 0 {
        parts.push(unit(months, "mon", "mons"));
    }
    if days != 0 {
        parts.push(unit(days, "day", "days"));
    }
    if micros != 0 || parts.is_empty() {
        let sign = if micros < 0 { "-" } else { "" };
        let all = micros.unsigned_abs();
        let (seconds, fraction) = (all / 1_000_000, all % 1_000_000);
        let mut time = format!("{sign}{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60);
        if fraction != 0 {
            time.push_str(format!(".{fraction:06}").trim_end_matches('0'));
        }
        parts.push(time);
    }
    Some(parts.join(" "))
}

async fn postgres(os: Arc<dyn crate::os::Os>, target: &Target, ask: &Ask) -> Result<Vec<ResultSet>, String> {
    let (host, port) = target.connect_to();
    let stream = os.tcp_connect(host, port, CONNECT).await?;
    let mut config = tokio_postgres::Config::new();
    config.host(&target.host).dbname(&target.database).user(&target.user).password(&target.password).application_name("Task Proxy");
    config.ssl_mode(match target.tls.as_str() {
        "disable" => tokio_postgres::config::SslMode::Disable,
        "require" => tokio_postgres::config::SslMode::Require,
        _ => tokio_postgres::config::SslMode::Prefer,
    });
    let (client, connection) = if target.tls == "disable" {
        let (client, connection) = config.connect_raw(stream, tokio_postgres::NoTls).await.map_err(|err| format!("PostgreSQL refused: {}", pg_why(&err, &target.host)))?;
        (client, tokio::spawn(connection))
    } else {
        let mut make = tokio_postgres_rustls::MakeRustlsConnect::new(tls_config(target.trust_cert)?);
        // (Making the connector can't fail: a host name that isn't one fails when connecting)
        let Ok(tls) = tokio_postgres::tls::MakeTlsConnect::<tokio::net::TcpStream>::make_tls_connect(&mut make, &target.host);
        let (client, connection) = config.connect_raw(stream, tls).await.map_err(|err| format!("PostgreSQL refused: {}", pg_why(&err, &target.host)))?;
        (client, tokio::spawn(connection))
    };
    // (Ended however this ends, the connection with it: the server rolls back what it was given)
    struct Ends(tokio::task::JoinHandle<Result<(), tokio_postgres::Error>>);
    impl Drop for Ends {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let _connection = Ends(connection);
    let error = |err: tokio_postgres::Error| pg_why(&err, &target.host);
    // A read runs in a read-only transaction that's rolled back, a change in one committed once it's done. A change
    // that's only a procedure called runs on its own, as a procedure that commits (ending in COMMIT) can't inside a
    // transaction (2026-12-19: `call public.UpdatePendingDomains()` was refused with "invalid transaction termination").
    let own = !ask.read_only && super::lone_call(&ask.sql);
    if !own {
        client.batch_execute(if ask.read_only { "BEGIN READ ONLY" } else { "BEGIN" }).await.map_err(error)?;
    }
    // Rows read as they come, never all of them first (a table of millions was held whole to keep its first
    // thousand). A read stops once it has a row more than it keeps: what's left isn't read, and leaving rolls it back.
    let mut stopped = false;
    let ran: Result<Vec<ResultSet>, String> = async {
        use futures_util::TryStreamExt;
        let mut sets = Vec::new();
        if ask.params.is_empty() {
            // (Several statements, each value as text, the types of each one's columns learned first)
            let mut types = pg_column_types(&client, &ask.sql, !own).await;
            let mut kept: Option<Keeper> = None;
            let mut bools: Vec<bool> = Vec::new();
            let messages = client.simple_query_raw(&ask.sql).await.map_err(error)?;
            let mut messages = std::pin::pin!(messages);
            while let Some(message) = messages.try_next().await.map_err(error)? {
                match message {
                    tokio_postgres::SimpleQueryMessage::RowDescription(columns) => {
                        let names: Vec<String> = columns.iter().map(|c| c.name().to_string()).collect();
                        bools = take_types(&mut types, &names);
                        kept = Some(Keeper::new(names, ask.rows));
                    }
                    tokio_postgres::SimpleQueryMessage::Row(row) => {
                        let keeper = kept.get_or_insert_with(|| Keeper::new(row.columns().iter().map(|c| c.name().to_string()).collect(), ask.rows));
                        keeper.push(|| (0..row.len()).map(|i| pg_text_value(row.get(i), bools.get(i).copied().unwrap_or(false))).collect());
                        if ask.read_only && keeper.set.truncated {
                            stopped = true;
                            sets.extend(kept.take().map(|k| k.set));
                            break;
                        }
                    }
                    tokio_postgres::SimpleQueryMessage::CommandComplete(n) => match kept.take() {
                        Some(keeper) => sets.push(keeper.set),
                        None => sets.push(ResultSet { affected: Some(n), ..ResultSet::default() }),
                    },
                    _ => {}
                }
            }
        } else {
            let params: Vec<TextParam> = ask.params.iter().cloned().map(TextParam).collect();
            let refs: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = params.iter().map(|p| p as &(dyn tokio_postgres::types::ToSql + Sync)).collect();
            let statement = client.prepare(&ask.sql).await.map_err(error)?;
            let columns: Vec<String> = statement.columns().iter().map(|c| c.name().to_string()).collect();
            if columns.is_empty() {
                let n = client.execute(&statement, &refs).await.map_err(error)?;
                sets.push(ResultSet { affected: Some(n), ..ResultSet::default() });
            } else {
                let mut keeper = Keeper::new(columns, ask.rows);
                let rows = client.query_raw(&statement, refs.iter().copied()).await.map_err(error)?;
                let mut rows = std::pin::pin!(rows);
                while let Some(row) = rows.try_next().await.map_err(error)? {
                    keeper.push(|| (0..row.len()).map(|i| pg_value(&row, i)).collect());
                    if ask.read_only && keeper.set.truncated {
                        stopped = true;
                        break;
                    }
                }
                sets.push(keeper.set);
            }
        }
        Ok(sets)
    }
    .await;
    if stopped || own {
        return ran;
    }
    let end = if ran.is_ok() && !ask.read_only { "COMMIT" } else { "ROLLBACK" };
    let ended = client.batch_execute(end).await.map_err(error);
    let sets = ran?;
    ended?;
    Ok(sets)
}

// --- SQL Server --------------------------------------------------------------------------------------------------

/// A SQL Server value as JSON.
fn mssql_value(data: &tiberius::ColumnData<'static>) -> Value {
    use tiberius::{ColumnData as D, FromSql};
    let date = |v: Option<String>| v.map_or(Value::Null, Value::String);
    match data {
        D::U8(v) => json!(v),
        D::I16(v) => json!(v),
        D::I32(v) => json!(v),
        D::I64(v) => json!(v),
        D::F32(v) => v.map_or(Value::Null, |f| float(f as f64)),
        D::F64(v) => v.map_or(Value::Null, float),
        D::Bit(v) => json!(v),
        D::String(v) => v.as_ref().map_or(Value::Null, |s| json!(s.to_string())),
        D::Guid(v) => v.map_or(Value::Null, |g| json!(g.to_string())),
        D::Binary(v) => v.as_ref().map_or(Value::Null, |b| bytes_value(b)),
        D::Numeric(v) => v.map_or(Value::Null, |n| json!(n.to_string())),
        D::Xml(v) => v.as_ref().map_or(Value::Null, |x| json!(x.to_string())),
        D::DateTime(_) | D::SmallDateTime(_) | D::DateTime2(_) => date(chrono::NaiveDateTime::from_sql(data).ok().flatten().map(|d| d.to_string())),
        D::Date(_) => date(chrono::NaiveDate::from_sql(data).ok().flatten().map(|d| d.to_string())),
        D::Time(_) => date(chrono::NaiveTime::from_sql(data).ok().flatten().map(|d| d.to_string())),
        D::DateTimeOffset(_) => date(chrono::DateTime::<chrono::FixedOffset>::from_sql(data).ok().flatten().map(|d| d.to_rfc3339())),
    }
}

async fn sql_server(os: Arc<dyn crate::os::Os>, target: &Target, ask: &Ask) -> Result<Vec<ResultSet>, String> {
    use futures_util::TryStreamExt;
    use tokio_util::compat::TokioAsyncWriteCompatExt;
    let (host, port) = target.connect_to();
    let stream = os.tcp_connect(host, port, CONNECT).await?;
    stream.set_nodelay(true).map_err(|err| err.to_string())?;
    let mut config = tiberius::Config::new();
    config.host(&target.host);
    config.port(target.port);
    if !target.database.is_empty() {
        config.database(&target.database);
    }
    config.application_name("Task Proxy");
    config.authentication(tiberius::AuthMethod::sql_server(&target.user, &target.password));
    if target.trust_cert {
        config.trust_cert();
    }
    config.encryption(match target.tls.as_str() {
        "disable" => tiberius::EncryptionLevel::NotSupported,
        "require" => tiberius::EncryptionLevel::Required,
        _ => tiberius::EncryptionLevel::On,
    });
    crate::common::use_tls();
    let mut client = tiberius::Client::connect(config, stream.compat_write()).await.map_err(|err| {
        // (Its errors keep only the text of their cause)
        let advice = if err.to_string().contains("invalid peer certificate") { format!(". {CERTIFICATE_ADVICE}") } else { String::new() };
        format!("SQL Server refused: {}{advice}", why(&err, &target.host))
    })?;
    client.simple_query("SET XACT_ABORT ON; BEGIN TRANSACTION").await.map_err(|e| e.to_string())?.into_results().await.map_err(|e| e.to_string())?;
    let ran: Result<Vec<ResultSet>, String> = async {
        let params: Vec<&dyn tiberius::ToSql> = ask.params.iter().map(|p| p as &dyn tiberius::ToSql).collect();
        let mut stream = if params.is_empty() { client.simple_query(ask.sql.as_str()).await } else { client.query(ask.sql.as_str(), &params).await }.map_err(|e| e.to_string())?;
        let mut sets: Vec<ResultSet> = Vec::new();
        let mut kept: Option<Keeper> = None;
        while let Some(item) = stream.try_next().await.map_err(|e| e.to_string())? {
            match item {
                tiberius::QueryItem::Metadata(meta) => {
                    if let Some(done) = kept.take() {
                        sets.push(done.set);
                    }
                    kept = Some(Keeper::new(meta.columns().iter().map(|c| c.name().to_string()).collect(), ask.rows));
                }
                tiberius::QueryItem::Row(row) => {
                    let keeper = kept.get_or_insert_with(|| Keeper::new(row.columns().iter().map(|c| c.name().to_string()).collect(), ask.rows));
                    keeper.push(|| row.cells().map(|(_, data)| mssql_value(data)).collect());
                }
            }
        }
        if let Some(done) = kept.take() {
            sets.push(done.set);
        }
        Ok(sets)
    }
    .await;
    let end = if ran.is_ok() && !ask.read_only { "COMMIT TRANSACTION" } else { "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION" };
    let ended = match client.simple_query(end).await {
        Ok(stream) => stream.into_results().await.map(|_| ()).map_err(|e| e.to_string()),
        Err(err) => Err(err.to_string()),
    };
    let sets = ran?;
    ended?;
    Ok(sets)
}

// --- MySQL -------------------------------------------------------------------------------------------------------

/// A MySQL value as JSON.
fn mysql_value(v: mysql_async::Value) -> Value {
    use mysql_async::Value as V;
    match v {
        V::NULL => Value::Null,
        V::Bytes(b) => bytes_value(&b),
        V::Int(i) => json!(i),
        V::UInt(u) => json!(u),
        V::Float(f) => float(f as f64),
        V::Double(d) => float(d),
        V::Date(y, mo, d, h, mi, s, us) => json!(format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}{}", if us > 0 { format!(".{us:06}") } else { String::new() })),
        V::Time(neg, d, h, mi, s, us) => json!(format!("{}{}{:02}:{mi:02}:{s:02}{}", if neg { "-" } else { "" }, if d > 0 { format!("{d} ") } else { String::new() }, h, if us > 0 { format!(".{us:06}") } else { String::new() })),
    }
}

/// A MySQL result's sets read, as many rows kept as asked.
async fn mysql_sets<P: mysql_async::prelude::Protocol>(mut result: mysql_async::QueryResult<'_, 'static, P>, most: usize) -> Result<Vec<ResultSet>, String> {
    let mut sets = Vec::new();
    loop {
        let columns = result.columns();
        let mut keeper = Keeper::new(columns.as_ref().map(|c| c.iter().map(|c| c.name_str().to_string()).collect()).unwrap_or_default(), most);
        while let Some(row) = result.next().await.map_err(|e| e.to_string())? {
            keeper.push(|| row.unwrap().into_iter().map(mysql_value).collect());
        }
        if keeper.set.columns.is_empty() {
            keeper.set.affected = Some(result.affected_rows());
        }
        sets.push(keeper.set);
        if result.is_empty() {
            break;
        }
    }
    Ok(sets)
}

async fn mysql(os: Arc<dyn crate::os::Os>, target: &Target, ask: &Ask) -> Result<Vec<ResultSet>, String> {
    use mysql_async::prelude::Queryable;
    // (Reachable through the computer first: MySQL's client connects by itself, to the VPN's forward when there's one)
    let (host, port) = target.connect_to();
    drop(os.tcp_connect(host, port, CONNECT).await?);
    crate::common::use_tls();
    let mut opts = mysql_async::OptsBuilder::default()
        .ip_or_hostname(host.to_string())
        .tcp_port(port)
        .user(Some(target.user.clone()))
        .pass(Some(target.password.clone()))
        .db_name((!target.database.is_empty()).then(|| target.database.clone()))
        .prefer_socket(false);
    if target.tls != "disable" {
        // (Through the VPN's forward, the certificate is still the database's own name's)
        let tls = mysql_async::SslOpts::default().with_danger_accept_invalid_certs(target.trust_cert);
        opts = opts.ssl_opts(Some(if target.via.is_some() { tls.with_danger_tls_hostname_override(Some(target.host.clone())) } else { tls }));
    }
    let mut connected = mysql_async::Conn::new(opts.clone()).await;
    // (When offered: a local server without it is connected to without it)
    if target.tls == "prefer" && matches!(connected, Err(mysql_async::Error::Driver(mysql_async::DriverError::NoClientSslFlagFromServer))) {
        connected = mysql_async::Conn::new(opts.ssl_opts(None::<mysql_async::SslOpts>)).await;
    }
    let mut conn = connected.map_err(|err| format!("MySQL refused: {}", why(&err, &target.host)))?;
    conn.query_drop(if ask.read_only { "START TRANSACTION READ ONLY" } else { "START TRANSACTION" }).await.map_err(|e| e.to_string())?;
    let ran = if ask.params.is_empty() {
        match conn.query_iter(ask.sql.as_str()).await {
            Ok(result) => mysql_sets(result, ask.rows).await,
            Err(err) => Err(err.to_string()),
        }
    } else {
        let params = mysql_async::Params::Positional(ask.params.iter().map(|p| mysql_async::Value::from(p.as_str())).collect());
        match conn.exec_iter(ask.sql.as_str(), params).await {
            Ok(result) => mysql_sets(result, ask.rows).await,
            Err(err) => Err(err.to_string()),
        }
    };
    let end = if ran.is_ok() && !ask.read_only { "COMMIT" } else { "ROLLBACK" };
    let ended = conn.query_drop(end).await.map_err(|e| e.to_string());
    let _ = conn.disconnect().await;
    let sets = ran?;
    ended?;
    Ok(sets)
}

// --- SQLite ------------------------------------------------------------------------------------------------------

/// A SQLite value as JSON.
fn sqlite_value(v: rusqlite::types::ValueRef<'_>) -> Value {
    use rusqlite::types::ValueRef as V;
    match v {
        V::Null => Value::Null,
        V::Integer(i) => json!(i),
        V::Real(f) => float(f),
        V::Text(t) => json!(String::from_utf8_lossy(t)),
        V::Blob(b) => json!(format!("({} bytes)", b.len())),
    }
}

/// Runs `ask` on a SQLite file, opened read only for a read, interrupted after `most`, its time limit: a query still
/// going then is rolled back and said to be stopped, never committed after its asker was told it stopped (a change
/// over its limit used to go on for up to ten minutes, then commit).
pub(crate) fn sqlite(target: &Target, ask: &Ask, most: std::time::Duration) -> Result<Vec<ResultSet>, String> {
    use rusqlite::OpenFlags as F;
    if !target.file.is_file() {
        return Err(format!("{} isn't there.", target.file.display()));
    }
    let flags = if ask.read_only { F::SQLITE_OPEN_READ_ONLY } else { F::SQLITE_OPEN_READ_WRITE } | F::SQLITE_OPEN_NO_MUTEX;
    let conn = rusqlite::Connection::open_with_flags(&target.file, flags).map_err(|err| format!("SQLite can't open it: {err}"))?;
    let interrupt = conn.get_interrupt_handle();
    let (done, finished) = std::sync::mpsc::channel::<()>();
    let late = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let was_late = late.clone();
    std::thread::spawn(move || {
        if finished.recv_timeout(most) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            was_late.store(true, std::sync::atomic::Ordering::SeqCst);
            interrupt.interrupt();
        }
    });
    conn.execute_batch("BEGIN").map_err(|e| e.to_string())?;
    let ran = (|| -> rusqlite::Result<Vec<ResultSet>> {
        let mut sets = Vec::new();
        use fallible_iterator::FallibleIterator;
        let mut batch = rusqlite::Batch::new(&conn, &ask.sql);
        while let Some(mut statement) = batch.next()? {
            for i in 1..=statement.parameter_count() {
                statement.raw_bind_parameter(i, ask.params.get(i - 1).map(String::as_str))?;
            }
            let columns: Vec<String> = statement.column_names().map(String::from).collect();
            if columns.is_empty() {
                let n = statement.raw_execute()?;
                sets.push(ResultSet { affected: Some(n as u64), ..ResultSet::default() });
                continue;
            }
            let count = columns.len();
            let mut keeper = Keeper::new(columns, ask.rows);
            let mut rows = statement.raw_query();
            while let Some(row) = rows.next()? {
                if keeper.set.rows.len() >= keeper.most {
                    keeper.set.truncated = true;
                    break;
                }
                let values = (0..count).map(|i| row.get_ref(i).map(sqlite_value)).collect::<rusqlite::Result<Vec<_>>>()?;
                keeper.push(|| values);
            }
            sets.push(keeper.set);
        }
        Ok(sets)
    })()
    .map_err(|err| err.to_string());
    let ran = if late.load(std::sync::atomic::Ordering::SeqCst) { Err(format!("The query took longer than {} s, and was stopped.", most.as_secs())) } else { ran };
    let end = if ran.is_ok() && !ask.read_only { "COMMIT" } else { "ROLLBACK" };
    let ended = conn.execute_batch(end).map_err(|e| e.to_string());
    let _ = done.send(());
    let sets = ran?;
    ended?;
    Ok(sets)
}

// --- SurrealDB ---------------------------------------------------------------------------------------------------

/// The address of a SurrealDB server's HTTP API.
fn surreal_url(target: &Target) -> String {
    let scheme = if target.tls == "disable" { "http" } else { "https" };
    format!("{scheme}://{}:{}", target.host, target.port)
}

/// `target` with its encryption settled: when offered (a local server only), whether the server answers with it, or
/// only without. Asked before a query is sent, so neither it nor the password goes unencrypted to one that has it.
async fn surreal_settled(os: &Arc<dyn crate::os::Os>, target: &Target) -> Target {
    const ANSWERS_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);
    let mut settled = target.clone();
    if target.tls != "prefer" {
        return settled;
    }
    for tls in ["require", "disable"] {
        settled.tls = String::from(tls);
        let ask = crate::os::HttpSend { method: String::from("GET"), url: format!("{}/health", surreal_url(&settled)), headers: Vec::new(), body: Vec::new(), most: 64 * 1024, timeout: ANSWERS_WITHIN, via: surreal_via(target), trust_cert: target.trust_cert };
        if os.http_send(ask).await.is_ok() {
            return settled;
        }
    }
    // (Neither answered: what's wrong is said for the encrypted one)
    settled.tls = String::from("require");
    settled
}

/// Where a SurrealDB server is reached instead: the VPN's forward, when there is one.
fn surreal_via(target: &Target) -> Option<std::net::SocketAddr> {
    target.via.as_ref().and_then(|(at, port)| format!("{at}:{port}").parse().ok())
}

/// SurrealDB's answer to `sql`: each statement's result, or the first one's error.
async fn surreal_ask(os: &Arc<dyn crate::os::Os>, target: &Target, sql: &str, params: &[String]) -> Result<Vec<Value>, String> {
    let mut url = url::Url::parse(&format!("{}/sql", surreal_url(target))).map_err(|err| err.to_string())?;
    for (i, value) in params.iter().enumerate() {
        url.query_pairs_mut().append_pair(&format!("p{}", i + 1), value);
    }
    let mut headers = vec![(String::from("Accept"), String::from("application/json"))];
    if !target.namespace.is_empty() {
        headers.push((String::from("surreal-ns"), target.namespace.clone()));
    }
    if !target.database.is_empty() {
        headers.push((String::from("surreal-db"), target.database.clone()));
    }
    if !target.user.is_empty() {
        let pair = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, format!("{}:{}", target.user, target.password));
        headers.push((String::from("Authorization"), format!("Basic {pair}")));
    }
    let send = crate::os::HttpSend { method: String::from("POST"), url: url.to_string(), headers, body: sql.as_bytes().to_vec(), most: 64 * 1024 * 1024, timeout: super::MOST_TIMEOUT, via: surreal_via(target), trust_cert: target.trust_cert };
    let reply = os.http_send(send).await?;
    let answer: Value = serde_json::from_slice(&reply.body).map_err(|_| format!("SurrealDB answered {}: {}", reply.status, String::from_utf8_lossy(&reply.body).chars().take(300).collect::<String>()))?;
    if !(200..300).contains(&reply.status) {
        return Err(answer["information"].as_str().or(answer["details"].as_str()).map(String::from).unwrap_or_else(|| format!("SurrealDB answered {}.", reply.status)));
    }
    let results = answer.as_array().cloned().unwrap_or_default();
    if let Some(failed) = results.iter().find(|r| r["status"] == "ERR") {
        return Err(failed["result"].as_str().unwrap_or("SurrealDB refused the query.").to_string());
    }
    Ok(results.into_iter().map(|r| r["result"].clone()).collect())
}

/// A SurrealDB result as a table: records' fields as columns, in the order first seen.
pub(crate) fn surreal_set(result: Value, most: usize) -> ResultSet {
    let records = match result {
        Value::Array(list) => list,
        Value::Null => Vec::new(),
        other => vec![other],
    };
    let mut columns: Vec<String> = Vec::new();
    for record in &records {
        match record {
            Value::Object(fields) => {
                for key in fields.keys() {
                    if !columns.contains(key) {
                        columns.push(key.clone());
                    }
                }
            }
            _ if !columns.iter().any(|c| c == "value") => columns.push(String::from("value")),
            _ => {}
        }
    }
    let mut keeper = Keeper::new(columns.clone(), most);
    for record in records {
        keeper.push(|| match &record {
            Value::Object(fields) => columns.iter().map(|c| fields.get(c).cloned().unwrap_or(Value::Null)).collect(),
            other => columns.iter().map(|c| if c == "value" { other.clone() } else { Value::Null }).collect(),
        });
    }
    keeper.set
}

async fn surreal(os: Arc<dyn crate::os::Os>, target: &Target, ask: &Ask) -> Result<Vec<ResultSet>, String> {
    // (SurrealDB's HTTP API can't roll a read back and still answer it: what reads is judged by its words alone)
    let results = surreal_ask(&os, &surreal_settled(&os, target).await, &ask.sql, &ask.params).await?;
    Ok(results.into_iter().map(|r| surreal_set(r, ask.rows)).collect())
}

async fn surreal_schema(os: Arc<dyn crate::os::Os>, target: &Target) -> Result<Value, String> {
    let target = &surreal_settled(&os, target).await;
    let db = surreal_ask(&os, target, "INFO FOR DB", &[]).await?.into_iter().next().unwrap_or(Value::Null);
    let tables: Vec<String> = db["tables"].as_object().or(db["tb"].as_object()).map(|t| t.keys().cloned().collect()).unwrap_or_default();
    let mut rows = Vec::new();
    for table in tables {
        if !table.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let info = surreal_ask(&os, target, &format!("INFO FOR TABLE {table}"), &[]).await?.into_iter().next().unwrap_or(Value::Null);
        let fields = info["fields"].as_object().or(info["fd"].as_object()).cloned().unwrap_or_default();
        if fields.is_empty() {
            rows.push((table.clone(), String::from("id"), String::from("record")));
        }
        for (name, definition) in fields {
            let kind = definition.as_str().and_then(|d| d.split(" TYPE ").nth(1)).map(|t| t.split_whitespace().next().unwrap_or_default().to_string()).unwrap_or_default();
            rows.push((table.clone(), name, kind));
        }
    }
    Ok(super::tables_of(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TLS for a connection trusting its server's own certificate is set up with the app's crypto, whichever provider
    /// the process installed (none, in a test).
    #[test]
    fn tls_trusting_the_servers_certificate_is_set_up_with_the_apps_crypto() {
        let config = tls_config(true).expect("TLS sets up");
        assert!(config.crypto_provider().cipher_suites.iter().any(|s| s.version() == &rustls::version::TLS13));
    }

    /// The binary form of a numeric, as PostgreSQL sends it.
    fn numeric(weight: i16, sign: u16, scale: u16, digits: &[u16]) -> Vec<u8> {
        let mut raw = Vec::new();
        for word in [digits.len() as u16, weight as u16, sign, scale].into_iter().chain(digits.iter().copied()) {
            raw.extend_from_slice(&word.to_be_bytes());
        }
        raw
    }

    /// Numerics, such as avg() and round() return, show as PostgreSQL writes them, not as their size in bytes.
    #[test]
    fn numerics_show_their_exact_decimal_value() {
        assert_eq!(pg_numeric(&numeric(0, 0, 0, &[242])).as_deref(), Some("242"));
        assert_eq!(pg_numeric(&numeric(1, 0, 0, &[1, 2345])).as_deref(), Some("12345"));
        assert_eq!(pg_numeric(&numeric(1, 0, 2, &[1, 2345, 6700])).as_deref(), Some("12345.67"));
        assert_eq!(pg_numeric(&numeric(-1, 0, 4, &[50])).as_deref(), Some("0.0050"));
        assert_eq!(pg_numeric(&numeric(0, 0x4000, 1, &[3, 1000])).as_deref(), Some("-3.1"));
        // Bytes PostgreSQL 18's numeric_send gave for 12345.67.
        assert_eq!(pg_numeric(&[0, 3, 0, 1, 0, 0, 0, 2, 0, 1, 0x09, 0x29, 0x1a, 0x2c]).as_deref(), Some("12345.67"));
        assert_eq!(pg_numeric(&numeric(2, 0, 0, &[1])).as_deref(), Some("100000000"));
        assert_eq!(pg_numeric(&numeric(0, 0, 2, &[])).as_deref(), Some("0.00"));
        assert_eq!(pg_numeric(&numeric(0, 0xC000, 0, &[])).as_deref(), Some("NaN"));
        assert_eq!(pg_numeric(&[0, 1]), None);
    }

    /// Intervals, such as subtracting times gives, show as PostgreSQL writes them.
    #[test]
    fn intervals_show_as_postgresql_writes_them() {
        let interval = |micros: i64, days: i32, months: i32| [&micros.to_be_bytes()[..], &days.to_be_bytes(), &months.to_be_bytes()].concat();
        assert_eq!(pg_interval(&interval(3_723_500_000, 0, 0)).as_deref(), Some("01:02:03.5"));
        assert_eq!(pg_interval(&interval(0, 2, 14)).as_deref(), Some("1 year 2 mons 2 days"));
        assert_eq!(pg_interval(&interval(-90_000_000, 1, 0)).as_deref(), Some("1 day -00:01:30"));
        assert_eq!(pg_interval(&interval(0, 0, 0)).as_deref(), Some("00:00:00"));
        // Bytes PostgreSQL 18's interval_send gave for '1 year 2 mons 2 days 01:02:03.5'.
        let sent = [0, 0, 0, 0, 0xdd, 0xf0, 0x19, 0xe0, 0, 0, 0, 2, 0, 0, 0, 0x0e];
        assert_eq!(pg_interval(&sent).as_deref(), Some("1 year 2 mons 2 days 01:02:03.5"));
        assert_eq!(pg_interval(&[0; 4]), None);
    }
}
