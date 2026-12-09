//! An OpenVPN profile (`.ovpn`) read: what AWS Client VPN's exported profiles hold, and what a plain OpenVPN client
//! profile shaped like them may add. Directives that would change how the tunnel works and that this client doesn't
//! do are refused with a reason; ones that only matter to a system-wide client (`dev`, `nobind`, `persist-tun`, ...)
//! are ignored.

/// How the client reaches the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto {
    Udp,
    Tcp,
}

impl Proto {
    fn read(text: &str) -> Option<Proto> {
        match text.to_ascii_lowercase().as_str() {
            "udp" | "udp4" | "udp6" => Some(Proto::Udp),
            "tcp" | "tcp-client" | "tcp4" | "tcp4-client" | "tcp6" | "tcp6-client" => Some(Proto::Tcp),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Proto::Udp => "UDP",
            Proto::Tcp => "TCP",
        }
    }
}

/// A server the profile names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub host: String,
    pub port: u16,
    pub proto: Proto,
}

/// The profile, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub remotes: Vec<Remote>,
    /// Each lookup asks for a random name under the server's (`remote-random-hostname`), as AWS's profiles do.
    pub random_hostname: bool,
    /// The certificate authority the server's certificate is checked against (PEM).
    pub ca: String,
    /// The client's own certificate and key (PEM), when the server checks clients by certificate.
    pub cert: Option<String>,
    pub key: Option<String>,
    /// The tls-crypt key (an OpenVPN static key: 256 bytes).
    pub tls_crypt: Option<Vec<u8>>,
    /// The data channel's cipher the profile names (`cipher`, `data-ciphers`); AES-256-GCM is the one supported.
    pub ciphers: Vec<String>,
    /// The server asks for a username and password (`auth-user-pass`).
    pub auth_user_pass: bool,
    /// Seconds between new keys the client asks for itself (`reneg-sec`; 0 never, the server may still ask).
    pub reneg_sec: u64,
    /// The server certificate's name checked (`verify-x509-name`): the name, and whether it's the whole subject's
    /// common name (`name`), a prefix (`name-prefix`) or the subject (`subject`).
    pub verify_name: Option<(String, String)>,
    /// A one-time code asked with the password (`static-challenge`): its prompt.
    pub static_challenge: Option<String>,
}

/// What the profile says, in a line for people: server, protocol, how it signs in.
impl Profile {
    pub fn summary(&self) -> String {
        let remote = self.remotes.first().map(|r| format!("{}:{} over {}", r.host, r.port, r.proto.name())).unwrap_or_default();
        let mut parts = vec![remote];
        if self.tls_crypt.is_some() {
            parts.push(String::from("tls-crypt"));
        }
        if self.auth_user_pass {
            parts.push(String::from("username and password"));
        }
        if self.cert.is_some() {
            parts.push(String::from("client certificate"));
        }
        if self.static_challenge.is_some() {
            parts.push(String::from("one-time code"));
        }
        parts.join(", ")
    }
}

/// A line's words, with quotes and backslash escapes read as OpenVPN reads them.
pub(crate) fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => {
                if let Some(next) = chars.next() {
                    word.push(next);
                }
            }
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                started = false;
            }
            (None, c) => {
                word.push(c);
                started = true;
            }
        }
    }
    if started || !word.is_empty() {
        out.push(word);
    }
    out
}

/// An OpenVPN static key file's text (`-----BEGIN OpenVPN Static key V1-----`, hex lines) read into its 256 bytes.
pub fn static_key(text: &str) -> Result<Vec<u8>, String> {
    let mut inside = false;
    let mut hex = String::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with("-----BEGIN OpenVPN Static key") {
            inside = true;
        } else if line.starts_with("-----END OpenVPN Static key") {
            inside = false;
        } else if inside {
            hex.push_str(line);
        }
    }
    let bytes = hex::decode(&hex).map_err(|_| String::from("The tls-crypt key isn't an OpenVPN static key."))?;
    if bytes.len() != 256 {
        return Err(format!("The tls-crypt key has {} bytes, where an OpenVPN static key has 256.", bytes.len()));
    }
    Ok(bytes)
}

/// Directives refused, each with why.
const REFUSED: &[(&str, &str)] = &[
    ("auth-federate", "signs in through a browser (SAML), which Task Proxy doesn't do: use a profile for Active Directory or certificate sign-in"),
    ("tls-auth", "uses tls-auth, which Task Proxy doesn't speak: it speaks tls-crypt"),
    ("tls-crypt-v2", "uses tls-crypt-v2, which Task Proxy doesn't speak: it speaks tls-crypt"),
    ("secret", "uses a static key without TLS, which Task Proxy doesn't do"),
    ("pkcs12", "keeps its certificate in a PKCS #12 file: put the certificate and key in the profile as <cert> and <key>"),
    ("http-proxy", "goes through an HTTP proxy, which Task Proxy doesn't do yet"),
    ("socks-proxy", "goes through a SOCKS proxy, which Task Proxy doesn't do yet"),
    ("dev-type", "names a device type, and only a routed tunnel (tun) is done"),
];

/// Reads a profile's text.
pub fn read(text: &str) -> Result<Profile, String> {
    let mut profile = Profile {
        remotes: Vec::new(),
        random_hostname: false,
        ca: String::new(),
        cert: None,
        key: None,
        tls_crypt: None,
        ciphers: Vec::new(),
        auth_user_pass: false,
        reneg_sec: 3600,
        verify_name: None,
        static_challenge: None,
    };
    let mut proto = Proto::Udp;
    let mut port = 1194u16;
    // (Remotes named before `port` or `proto` take them too, as OpenVPN reads them)
    let mut named: Vec<(String, Option<u16>, Option<Proto>)> = Vec::new();
    let text = text.replace("\r\n", "\n");
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        // An inline file: <ca> ... </ca>
        if let Some(tag) = trimmed.strip_prefix('<').and_then(|t| t.strip_suffix('>')).filter(|t| !t.starts_with('/')) {
            let end = format!("</{tag}>");
            let mut body = String::new();
            let mut closed = false;
            for inner in lines.by_ref() {
                if inner.trim() == end {
                    closed = true;
                    break;
                }
                body.push_str(inner);
                body.push('\n');
            }
            if !closed {
                return Err(format!("The profile's <{tag}> isn't closed with {end}."));
            }
            match tag {
                "ca" => profile.ca = body,
                "cert" => profile.cert = Some(body),
                "key" => profile.key = Some(body),
                "tls-crypt" => profile.tls_crypt = Some(static_key(&body)?),
                "tls-auth" => return Err(String::from("The profile uses tls-auth, which Task Proxy doesn't speak: it speaks tls-crypt.")),
                "tls-crypt-v2" => return Err(String::from("The profile uses tls-crypt-v2, which Task Proxy doesn't speak: it speaks tls-crypt.")),
                "pkcs12" => return Err(String::from("The profile keeps its certificate in PKCS #12: put the certificate and key in it as <cert> and <key>.")),
                // (<auth-user-pass> inline credentials are never kept: the password is a variable, or asked)
                _ => {}
            }
            continue;
        }
        let w = words(trimmed);
        let Some(name) = w.first().map(|n| n.trim_start_matches("--").to_ascii_lowercase()) else { continue };
        if let Some((_, why)) = REFUSED.iter().find(|(n, _)| *n == name) {
            return Err(format!("The profile {why}."));
        }
        let arg = |i: usize| w.get(i).cloned().unwrap_or_default();
        match name.as_str() {
            "remote" => {
                if w.len() < 2 {
                    return Err(String::from("A remote line names no server."));
                }
                let port = w.get(2).map(|p| p.parse::<u16>().map_err(|_| format!("remote {}: {p} isn't a port.", w[1]))).transpose()?;
                let proto = w.get(3).map(|p| Proto::read(p).ok_or_else(|| format!("remote {}: {p} isn't udp or tcp.", w[1]))).transpose()?;
                named.push((w[1].clone(), port, proto));
            }
            "proto" => proto = Proto::read(&arg(1)).ok_or_else(|| format!("proto {}: Task Proxy speaks udp or tcp.", arg(1)))?,
            "port" | "rport" => port = arg(1).parse().map_err(|_| format!("port {}: not a port.", arg(1)))?,
            "remote-random-hostname" => profile.random_hostname = true,
            "cipher" => profile.ciphers.insert(0, arg(1).to_ascii_uppercase()),
            "data-ciphers" | "ncp-ciphers" => profile.ciphers.extend(arg(1).split(':').map(|c| c.to_ascii_uppercase())),
            "auth-user-pass" => profile.auth_user_pass = true,
            "reneg-sec" => profile.reneg_sec = arg(1).parse().map_err(|_| format!("reneg-sec {}: a number of seconds.", arg(1)))?,
            "verify-x509-name" => profile.verify_name = Some((arg(1), if w.len() > 2 { arg(2) } else { String::from("subject") })),
            "static-challenge" => profile.static_challenge = Some(arg(1)),
            "dev" if !arg(1).starts_with("tun") => return Err(format!("dev {}: only a routed tunnel (tun) is done.", arg(1))),
            "ca" | "cert" | "key" | "tls-crypt" if w.len() > 1 && arg(1) != "[inline]" => {
                return Err(format!("{name} {} names a file: put it in the profile as <{name}> ... </{name}>, as AWS's profiles do.", arg(1)));
            }
            _ => {}
        }
    }
    for (host, p, pr) in named {
        profile.remotes.push(Remote { host, port: p.unwrap_or(port), proto: pr.unwrap_or(proto) });
    }
    if profile.remotes.is_empty() {
        return Err(String::from("The profile names no server (remote)."));
    }
    if profile.ca.trim().is_empty() {
        return Err(String::from("The profile has no certificate authority (<ca>), which the server's certificate is checked against."));
    }
    if profile.cert.is_some() != profile.key.is_some() {
        return Err(String::from("The profile has a client certificate without its key, or a key without its certificate."));
    }
    if !profile.ciphers.is_empty() && !profile.ciphers.iter().any(|c| c == "AES-256-GCM") {
        return Err(format!("The profile's cipher {} isn't done: Task Proxy's data channel is AES-256-GCM.", profile.ciphers.join(":")));
    }
    Ok(profile)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A tls-crypt key as OpenVPN writes one (made-up bytes).
    pub(crate) fn sample_key() -> String {
        let bytes: Vec<u8> = (0..256u32).map(|i| (i * 7 + 3) as u8).collect();
        let hex = hex::encode(bytes);
        let lines: Vec<&str> = (0..16).map(|i| &hex[i * 32..i * 32 + 32]).collect();
        format!("#\n# 2048 bit OpenVPN static key\n#\n-----BEGIN OpenVPN Static key V1-----\n{}\n-----END OpenVPN Static key V1-----\n", lines.join("\n"))
    }

    /// A profile shaped like AWS Client VPN's for Active Directory sign-in, with fake certificates.
    pub(crate) fn aws_profile(ca: &str, key: &str) -> String {
        format!(
            "client\ndev tun\nproto udp\nremote cvpn-endpoint-0123456789abcdef.prod.clientvpn.us-east-1.amazonaws.com 443\nremote-random-hostname\nresolv-retry infinite\nnobind\nremote-cert-tls server\ncipher AES-256-GCM\nverb 3\n<ca>\n{ca}</ca>\n\n<tls-crypt>\n{key}</tls-crypt>\nauth-user-pass\nreneg-sec 0\nverify-x509-name server name\n"
        )
    }

    #[test]
    fn an_aws_client_vpn_profile_is_read() {
        let text = aws_profile("-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n", &sample_key());
        let profile = read(&text).unwrap();
        assert_eq!(profile.remotes, vec![Remote { host: String::from("cvpn-endpoint-0123456789abcdef.prod.clientvpn.us-east-1.amazonaws.com"), port: 443, proto: Proto::Udp }]);
        assert!(profile.random_hostname);
        assert!(profile.auth_user_pass);
        assert_eq!(profile.reneg_sec, 0);
        assert_eq!(profile.ciphers, vec![String::from("AES-256-GCM")]);
        assert_eq!(profile.verify_name, Some((String::from("server"), String::from("name"))));
        assert_eq!(profile.tls_crypt.as_ref().map(Vec::len), Some(256));
        assert_eq!(profile.tls_crypt.as_ref().unwrap()[1], 10);
        assert!(profile.ca.contains("BEGIN CERTIFICATE"));
        assert_eq!(profile.cert, None);
        assert_eq!(profile.summary(), "cvpn-endpoint-0123456789abcdef.prod.clientvpn.us-east-1.amazonaws.com:443 over UDP, tls-crypt, username and password");
    }

    #[test]
    fn remotes_take_the_port_and_protocol_given_anywhere_and_their_own_first() {
        let text = "remote a.example.com\nremote b.example.com 1195 tcp\nport 8443\nproto tcp-client\n<ca>\nx\n</ca>\nstatic-challenge \"Enter MFA code\" 1\n";
        let profile = read(text).unwrap();
        assert_eq!(profile.remotes[0], Remote { host: String::from("a.example.com"), port: 8443, proto: Proto::Tcp });
        assert_eq!(profile.remotes[1], Remote { host: String::from("b.example.com"), port: 1195, proto: Proto::Tcp });
        assert_eq!(profile.static_challenge.as_deref(), Some("Enter MFA code"));
    }

    #[test]
    fn what_task_proxy_does_not_do_is_refused_with_a_reason() {
        let ca = "<ca>\nx\n</ca>\n";
        assert!(read(&format!("remote a 1\n{ca}auth-federate\n")).unwrap_err().contains("SAML"));
        assert!(read(&format!("remote a 1\n{ca}<tls-auth>\nx\n</tls-auth>\n")).unwrap_err().contains("tls-auth"));
        assert!(read(&format!("remote a 1\n{ca}cipher AES-128-CBC\n")).unwrap_err().contains("AES-256-GCM"));
        assert!(read(&format!("remote a 1\n{ca}ca /etc/ca.crt\n")).unwrap_err().contains("names a file"));
        assert!(read(ca).unwrap_err().contains("no server"));
        assert!(read("remote a 1\n").unwrap_err().contains("certificate authority"));
        assert!(read(&format!("remote a 1\n{ca}<tls-crypt>\n-----BEGIN OpenVPN Static key V1-----\n00\n-----END OpenVPN Static key V1-----\n</tls-crypt>\n")).unwrap_err().contains("256"));
        assert!(read("remote a 1\n<ca>\nx\n").unwrap_err().contains("isn't closed"));
    }

    #[test]
    fn words_are_read_with_quotes_as_openvpn_reads_them() {
        assert_eq!(words("static-challenge \"Enter the code\" 1"), vec!["static-challenge", "Enter the code", "1"]);
        assert_eq!(words("a 'b c' \"d\\\"e\" \"\""), vec!["a", "b c", "d\"e", ""]);
    }
}
