//! The extra TLS trust roots of a network (decision X-10): the PEM text checked as a set of
//! certificates, and what a person sees of each root.
//!
//! The DER of a root's name constraints is read by this module's own `Reader`, not by a library
//! (own-crypto audit item #18, lead's decision of 2026-12-15). The `NameConstraints` of
//! `x509-parser` drops the rules this module keeps (the exact tag of each type of name, the
//! refusal of an empty list, of a mask that is no prefix and of text beyond printable ASCII), and
//! its header parser alone would bring 21 crates into the browser's graph. The library is the
//! oracle instead: the differential test `the_reader_agrees_with_the_header_parser_of_asn1_rs`
//! holds `Reader` against `asn1_rs::Header` (a dev-dependency only) on generated inputs.

use std::net::{Ipv4Addr, Ipv6Addr};

use base64::Engine as _;
use rustls_pki_types::CertificateDer;
use serde::Serialize;
use sha2::{Digest, Sha256};

/// One extra root as `x network list` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TlsRoot {
    /// The SHA-256 of the root's DER, lower-case hex.
    pub fingerprint: String,
    /// The name constraints of the root, or none when it has none.
    pub name_constraints: Option<NameConstraints>,
}

/// The name constraints of a root: what its certificates may be issued for and for what never.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NameConstraints {
    pub permitted: Vec<NameSubtree>,
    pub excluded: Vec<NameSubtree>,
}

/// One subtree of a name constraint, by the type of the name and its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NameSubtree {
    #[serde(rename = "type")]
    pub kind: String,
    pub value: String,
}

/// The DER of every certificate of the PEM text `text`, in their order, each one that webpki
/// accepts as a trust anchor. A problem is worded to follow "its tls_roots".
///
/// This is the one reading of the text: what `check` accepts, what `x network list` shows and
/// what a network port trusts are the very bytes this returns. The text is read line by line:
///
/// - a line ends with `\n` or `\r\n`, and a lone `\r` anywhere is refused;
/// - each line is trimmed of spaces and tabs at both ends, so PEM indented inside a TOML string
///   reads as it does unindented;
/// - outside the blocks only blank lines are allowed, and a block begins with exactly
///   `-----BEGIN CERTIFICATE-----`: a block of another kind is refused;
/// - a line of a block holds only base64 characters and `=`, except its end, exactly
///   `-----END CERTIFICATE-----`: any other line that starts with `-----` is refused;
/// - a block is decoded here, once, and is one certificate, with nothing after it.
///
/// Nothing is taken and dropped in silence: a block that is broken (wherever it is) or has no
/// end, and any other text, is refused.
pub fn parse(text: &str) -> Result<Vec<Vec<u8>>, String> {
    let mut roots = Vec::new();
    // The line of the beginning and the base64 of the block being read.
    let mut open: Option<(usize, String)> = None;

    for (index, raw) in text.split('\n').enumerate() {
        let number = index + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.contains('\r') {
            return Err(format!("have a lone CR (line {number})"));
        }
        let line = line.trim_matches([' ', '\t']);

        match &mut open {
            None if line.is_empty() => {}
            None if line == BEGIN => open = Some((number, String::new())),
            None => {
                let other = line
                    .strip_prefix("-----BEGIN ")
                    .and_then(|rest| rest.strip_suffix("-----"));
                return Err(match other {
                    Some(kind) => format!(
                        "have a `{kind}` block (line {number}), and only `CERTIFICATE` blocks \
                         are roots"
                    ),
                    None => format!("have text outside the blocks (line {number})"),
                });
            }
            Some((begun, body)) if line == END => {
                roots.push(root_of(*begun, body)?);
                open = None;
            }
            Some(_) if line.starts_with("-----") => {
                return Err(format!(
                    "have a line (line {number}) in a block that starts with `-----` and is not \
                     `{END}`"
                ));
            }
            Some((_, body)) => {
                if !line.bytes().all(is_base64_character) {
                    return Err(format!(
                        "have a line (line {number}) in a block that is no base64"
                    ));
                }
                body.push_str(line);
            }
        }
    }
    if let Some((begun, _)) = open {
        return Err(format!("have a block (line {begun}) without its end"));
    }
    if roots.is_empty() {
        return Err("have no `CERTIFICATE` block".to_owned());
    }

    Ok(roots)
}

const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const END: &str = "-----END CERTIFICATE-----";

fn is_base64_character(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=')
}

/// The DER of the block that began at line `begun` with the base64 `body`, if it is one
/// certificate that webpki accepts as a trust anchor.
fn root_of(begun: usize, body: &str) -> Result<Vec<u8>, String> {
    // The error of the decoder is left out: its offset is into the joined body, which no line of
    // the text has.
    let der = base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|_| {
            format!(
                "have a bad block (line {begun}): its base64 is not canonical (padding at the \
                 end and only there, and no bits after the data)"
            )
        })?;
    webpki::anchor_from_trusted_cert(&CertificateDer::from(der.as_slice())).map_err(|error| {
        format!(
            "have a block (line {begun}) that is no certificate that can be a trust anchor: \
             {error}"
        )
    })?;

    Ok(der)
}

/// The fingerprint of a root: the SHA-256 of its DER, lower-case hex. The one implementation.
pub fn fingerprint(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

/// What a person sees of the root with the DER `der`: its fingerprint and its name constraints,
/// read from the very extension that webpki enforces.
pub fn describe(der: &[u8]) -> Result<TlsRoot, String> {
    let certificate = CertificateDer::from(der);
    let anchor = webpki::anchor_from_trusted_cert(&certificate)
        .map_err(|error| format!("have a certificate that can be no trust anchor: {error}"))?;
    let name_constraints = anchor
        .name_constraints
        .map(|constraints| name_constraints_of(constraints.as_ref()))
        .transpose()?;

    Ok(TlsRoot {
        fingerprint: fingerprint(der),
        name_constraints,
    })
}

/// The `NameConstraints` of RFC 5280 in the grammar of webpki 0.103: the contents of the
/// extension's sequence (webpki hands over no header) are `[0]` permitted subtrees, then `[1]`
/// excluded subtrees, each at most once and nothing after them. A subtree is a sequence of one
/// `GeneralName` with its exact tag and no `minimum` or `maximum`.
///
/// Stricter than webpki, so that nothing opens: an empty extension, an empty `[0]` and an empty
/// `[1]` are refused (RFC 5280 forbids them, and webpki reads them as no restriction while the
/// list would show a root that permits nothing), a mask of an address that is no prefix is
/// refused, and so is a text (an e-mail address, a DNS name, a URI) with a byte outside printable
/// ASCII, 0x20 to 0x7E. A value that is an error of webpki only when a name is matched, such as
/// the DNS constraint `*.localhost`, is not mirrored: webpki refuses every DNS leaf under it, so
/// such a root fails closed at verification and is listed as it is written.
fn name_constraints_of(der: &[u8]) -> Result<NameConstraints, String> {
    let problem = |what: &str| format!("have name constraints that are bad DER: {what}");
    if der.is_empty() {
        return Err(problem("the extension is empty"));
    }
    let mut rest = der;
    let mut constraints = NameConstraints {
        permitted: Vec::new(),
        excluded: Vec::new(),
    };

    for (tag, list) in [
        (PERMITTED, &mut constraints.permitted),
        (EXCLUDED, &mut constraints.excluded),
    ] {
        if rest.first() != Some(&tag) {
            continue;
        }
        let (_, content, after) = Reader::tlv(rest).map_err(|what| problem(&what))?;
        rest = after;
        if content.is_empty() {
            return Err(problem("a list of subtrees is empty"));
        }
        let mut subtrees = content;
        while !subtrees.is_empty() {
            let (tag, subtree, after) = Reader::tlv(subtrees).map_err(|what| problem(&what))?;
            subtrees = after;
            if tag != SEQUENCE {
                return Err(problem("a subtree is no sequence"));
            }
            let (name_tag, name, after_name) =
                Reader::tlv(subtree).map_err(|what| problem(&what))?;
            if !after_name.is_empty() {
                return Err(problem(
                    "a subtree has more than its name (a minimum or a maximum)",
                ));
            }
            list.push(subtree_of(name_tag, name).map_err(|what| problem(&what))?);
        }
    }
    if !rest.is_empty() {
        return Err(problem(
            "an element is neither the permitted nor the excluded subtrees",
        ));
    }

    Ok(constraints)
}

const SEQUENCE: u8 = 0x30;
const PERMITTED: u8 = 0xA0;
const EXCLUDED: u8 = 0xA1;

/// A `GeneralName` of a subtree by its tag and contents. The tags are the ones of RFC 5280 and
/// webpki: `[n]` primitive (`0x80 | n`) for the names that are strings, `[n]` constructed
/// (`0xA0 | n`) for `otherName`, `x400Address`, `directoryName` and `ediPartyName`.
fn subtree_of(tag: u8, name: &[u8]) -> Result<NameSubtree, String> {
    let text = |kind: &str| -> Result<NameSubtree, String> {
        if !name.iter().all(|byte| (0x20..=0x7E).contains(byte)) {
            return Err(format!("a {kind} is no printable ASCII"));
        }
        let value = String::from_utf8(name.to_vec()).expect("printable ASCII is UTF-8");

        Ok(NameSubtree {
            kind: kind.to_owned(),
            value,
        })
    };
    let bytes = |kind: &str| NameSubtree {
        kind: kind.to_owned(),
        value: hex::encode(name),
    };

    match tag {
        0xA0 => Ok(bytes("other_name")),
        0x81 => text("rfc822_name"),
        0x82 => text("dns_name"),
        0xA3 => Ok(bytes("x400_address")),
        0xA4 => Ok(bytes("directory_name")),
        0xA5 => Ok(bytes("edi_party_name")),
        0x86 => text("uri"),
        0x87 => address_subtree(name),
        0x88 => Ok(bytes("registered_id")),
        other => Err(format!(
            "a name of the tag {other:#04x}, which is no type of a name"
        )),
    }
}

/// An `iPAddress` subtree: an address and its mask, 4 + 4 or 16 + 16 bytes exactly, as
/// `address/prefix`. A mask that is no prefix (ones, then zeros) is refused.
fn address_subtree(name: &[u8]) -> Result<NameSubtree, String> {
    let address = match name.len() {
        8 => {
            let (address, _) = name.split_at(4);

            Ipv4Addr::from(<[u8; 4]>::try_from(address).expect("4 bytes")).to_string()
        }
        32 => {
            let (address, _) = name.split_at(16);

            Ipv6Addr::from(<[u8; 16]>::try_from(address).expect("16 bytes")).to_string()
        }
        other => {
            return Err(format!(
                "an address of {other} bytes, and an address with its mask is 8 or 32"
            ));
        }
    };
    let mask = &name[name.len() / 2..];
    let prefix = mask.iter().map(|byte| byte.count_ones()).sum::<u32>();
    let contiguous = mask
        .iter()
        .flat_map(|byte| (0..8).rev().map(move |bit| byte >> bit & 1))
        .skip_while(|bit| *bit == 1)
        .all(|bit| bit == 0);
    if !contiguous {
        return Err("an address with a mask that is no prefix (ones, then zeros)".to_owned());
    }

    Ok(NameSubtree {
        kind: "ip_address".to_owned(),
        value: format!("{address}/{prefix}"),
    })
}

/// A reader of DER: one tag-length-value at a time, as webpki reads one.
struct Reader;

impl Reader {
    /// webpki's limit: a length of this or more is refused (its `TWO_BYTE_DER_SIZE`).
    const LENGTH_LIMIT: usize = 0xFFFF;

    /// The tag, the contents and the rest of `input`, whose first element is one TLV. The tag is
    /// one byte: the high tag number form (low bits all ones), which webpki refuses, is no tag of
    /// a constraint, so [`name_constraints_of`] and [`subtree_of`] refuse it as any other tag
    /// they do not know. The length is definite, minimal, of at most two length bytes and below
    /// [`Self::LENGTH_LIMIT`].
    fn tlv(input: &[u8]) -> Result<(u8, &[u8], &[u8]), String> {
        let [tag, first, rest @ ..] = input else {
            return Err("an element is cut short".to_owned());
        };
        let (length, rest) = match (*first, rest) {
            (short @ 0..=0x7F, rest) => (usize::from(short), rest),
            (0x81, [length, rest @ ..]) if *length >= 0x80 => (usize::from(*length), rest),
            (0x82, [high, low, rest @ ..]) if *high != 0 => {
                (usize::from(*high) << 8 | usize::from(*low), rest)
            }
            _ => return Err("a length is no minimal definite length of up to two bytes".to_owned()),
        };
        if length >= Self::LENGTH_LIMIT {
            return Err("a length is beyond what webpki reads".to_owned());
        }
        if rest.len() < length {
            return Err("an element is longer than its input".to_owned());
        }
        let (content, after) = rest.split_at(length);

        Ok((*tag, content, after))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A CA's certificate as DER, with the name constraints given.
    fn ca_der(
        permitted: Vec<rcgen::GeneralSubtree>,
        excluded: Vec<rcgen::GeneralSubtree>,
    ) -> Vec<u8> {
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        if !permitted.is_empty() || !excluded.is_empty() {
            params.name_constraints = Some(rcgen::NameConstraints {
                permitted_subtrees: permitted,
                excluded_subtrees: excluded,
            });
        }
        let key = rcgen::KeyPair::generate().unwrap();

        params.self_signed(&key).unwrap().der().to_vec()
    }

    fn subtree(kind: &str, value: &str) -> NameSubtree {
        NameSubtree {
            kind: kind.to_owned(),
            value: value.to_owned(),
        }
    }

    #[test]
    fn a_root_without_name_constraints_has_none() {
        let der = ca_der(vec![], vec![]);

        let root = describe(&der).unwrap();

        assert_eq!(root.name_constraints, None);
        assert_eq!(root.fingerprint, fingerprint(&der));
    }

    #[test]
    fn the_name_constraints_of_a_root_are_listed_by_type_and_value() {
        use rcgen::{CidrSubnet, GeneralSubtree};
        let der = ca_der(
            vec![
                GeneralSubtree::IpAddress(CidrSubnet::from_v4_prefix([10, 0, 0, 1], 32)),
                GeneralSubtree::IpAddress(CidrSubnet::from_v4_prefix([192, 168, 0, 0], 16)),
                GeneralSubtree::IpAddress(CidrSubnet::from_v6_prefix(
                    [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                    32,
                )),
                GeneralSubtree::DnsName(".lan".to_owned()),
                GeneralSubtree::Rfc822Name("ops@example.com".to_owned()),
            ],
            vec![GeneralSubtree::DnsName(String::new())],
        );

        let constraints = describe(&der).unwrap().name_constraints.unwrap();

        assert_eq!(
            constraints.permitted,
            vec![
                subtree("ip_address", "10.0.0.1/32"),
                subtree("ip_address", "192.168.0.0/16"),
                subtree("ip_address", "2001:db8::/32"),
                subtree("dns_name", ".lan"),
                subtree("rfc822_name", "ops@example.com"),
            ]
        );
        assert_eq!(constraints.excluded, vec![subtree("dns_name", "")]);
    }

    #[test]
    fn a_root_with_only_excluded_subtrees_has_no_permitted_ones() {
        use rcgen::GeneralSubtree;
        let der = ca_der(
            vec![],
            vec![GeneralSubtree::DnsName("example.com".to_owned())],
        );

        let constraints = describe(&der).unwrap().name_constraints.unwrap();

        assert_eq!(constraints.permitted, vec![]);
        assert_eq!(
            constraints.excluded,
            vec![subtree("dns_name", "example.com")]
        );
    }

    // ---- the walk of the PEM text: one parser for what is checked, listed and trusted ----

    /// A CA's certificate as PEM text.
    fn ca_pem() -> String {
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let key = rcgen::KeyPair::generate().unwrap();

        params.self_signed(&key).unwrap().pem()
    }

    /// The DER of the root the text `text` gives, one by one.
    fn fingerprints_of(text: &str) -> Vec<String> {
        parse(text)
            .unwrap()
            .iter()
            .map(|der| fingerprint(der))
            .collect()
    }

    #[test]
    fn the_fingerprint_is_the_sha256_in_lower_case_hex() {
        assert_eq!(
            fingerprint(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn an_end_line_with_trailing_text_does_not_close_a_block() {
        let (first, second) = (ca_pem(), ca_pem());
        let text = first.replace(
            "-----END CERTIFICATE-----",
            "-----END CERTIFICATE----- and more",
        ) + &second;

        let refused = parse(&text).unwrap_err();

        assert!(refused.contains("block"), "{refused}");
    }

    #[test]
    fn a_lone_carriage_return_is_refused_wherever_it_is() {
        let pem = ca_pem();
        let body_line = pem.lines().nth(1).unwrap().to_owned();
        let middle = pem.replacen(
            &body_line,
            &format!("{}\r{}", &body_line[..8], &body_line[8..]),
            1,
        );
        let as_separator = pem.replace('\n', "\r");
        let before_begin = format!("\r{pem}");

        for (what, text) in [
            ("inside a line of a block", middle),
            ("as the only line end", as_separator),
            ("outside the blocks", before_begin),
        ] {
            let refused = parse(&text).unwrap_err();
            assert!(refused.contains("CR"), "{what}: {refused}");
        }
        // A line that ends with CR LF is a line.
        assert_eq!(parse(&pem.replace('\n', "\r\n")).unwrap().len(), 1);
    }

    #[test]
    fn a_begin_line_with_trailing_text_does_not_open_a_block() {
        let pem = ca_pem();
        let text = pem.replacen(
            "-----BEGIN CERTIFICATE-----",
            "-----BEGIN CERTIFICATE----- note",
            1,
        );

        let refused = parse(&text).unwrap_err();

        assert!(refused.contains("outside the blocks"), "{refused}");
        assert!(refused.contains("line 1"), "{refused}");
    }

    /// A CA's certificate as PEM text whose DER needs padding in base64, and the number of `=`
    /// that end it.
    fn ca_pem_with_padding() -> (String, usize) {
        for name_length in 1.. {
            let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
            params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
            params
                .distinguished_name
                .push(rcgen::DnType::CommonName, "n".repeat(name_length));
            let key = rcgen::KeyPair::generate().unwrap();
            let pem = params.self_signed(&key).unwrap().pem();
            let tail = pem.trim_end().lines().nth_back(1).unwrap();
            let padding = tail.matches('=').count();
            if padding > 0 {
                return (pem, padding);
            }
        }
        unreachable!()
    }

    /// The PEM text of a certificate that needs padding, and two texts of the same data that are
    /// not canonical base64: without its padding, and with bits after the data that belong to
    /// no byte.
    fn canonical_unpadded_and_noisy() -> (String, String, String) {
        let (pem, padding) = ca_pem_with_padding();
        let lines: Vec<&str> = pem.lines().collect();
        let last = lines.len() - 2;
        let data = lines[last].trim_end_matches('=');
        let with_tail = |tail: &str| {
            let mut changed = lines.clone();
            changed[last] = tail;

            changed.join("\n") + "\n"
        };
        let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let symbol = data.chars().last().unwrap();
        let value = alphabet.find(symbol).unwrap();
        assert_eq!(value & 1, 0, "canonical trailing bits are zero");
        let noisy_symbol = alphabet.chars().nth(value | 1).unwrap();
        let noisy = with_tail(&format!(
            "{}{noisy_symbol}{}",
            &data[..data.len() - 1],
            "=".repeat(padding)
        ));

        (pem.clone(), with_tail(data), noisy)
    }

    #[test]
    fn base64_is_canonical_in_padding_and_in_the_bits_after_the_data() {
        let (pem, unpadded, noisy) = canonical_unpadded_and_noisy();

        assert_eq!(parse(&pem).unwrap().len(), 1);
        for (what, text) in [("no padding", unpadded), ("trailing bits", noisy)] {
            let refused = parse(&text).unwrap_err();
            assert!(refused.contains("bad block"), "{what}: {refused}");
        }
    }

    #[test]
    fn a_bad_base64_block_is_named_by_its_line_and_never_by_an_offset_into_the_body() {
        let (_, unpadded, noisy) = canonical_unpadded_and_noisy();

        for (what, text) in [("no padding", unpadded), ("trailing bits", noisy)] {
            let refused = parse(&format!("\n\n{text}")).unwrap_err();

            assert!(refused.contains("bad block (line 3)"), "{what}: {refused}");
            assert!(!refused.contains("offset"), "{what}: {refused}");
        }
    }

    #[test]
    fn two_files_glued_without_a_final_newline_are_refused() {
        let first = ca_pem();
        let second = ca_pem();
        let glued = format!("{}{second}", first.trim_end());

        let refused = parse(&glued).unwrap_err();

        assert!(refused.contains("block"), "{refused}");
    }

    #[test]
    fn indented_pem_is_read_as_it_is_checked_listed_and_trusted() {
        let (first, second) = (ca_pem(), ca_pem());
        let plain = format!("{first}\n{second}");
        let indented: String = plain
            .lines()
            .map(|line| {
                if line.is_empty() {
                    "\n".to_owned()
                } else {
                    format!("  \t{line} \t\n")
                }
            })
            .collect();

        assert_eq!(fingerprints_of(&indented), fingerprints_of(&plain));
        assert_eq!(fingerprints_of(&indented).len(), 2);
    }

    #[test]
    fn a_line_that_starts_a_marker_inside_a_block_is_refused() {
        let pem = ca_pem();
        for (what, inside) in [
            ("a second begin", "-----BEGIN CERTIFICATE-----"),
            ("an end of another kind", "-----END PRIVATE KEY-----"),
            ("a marker with trailing text", "-----END CERTIFICATE----- x"),
            ("dashes", "-----"),
        ] {
            let text = pem.replacen('\n', &format!("\n{inside}\n"), 1);

            let refused = parse(&text).unwrap_err();

            assert!(refused.contains("-----"), "{what}: {refused}");
        }
    }

    #[test]
    fn a_line_of_a_block_holds_only_base64_characters_and_padding() {
        let pem = ca_pem();
        for (what, first_line) in [
            ("a space inside", "MIIB MIIB"),
            ("a dash", "MII-"),
            ("an underscore (url-safe base64)", "MII_"),
            ("a non-ASCII letter", "MIIB\u{0141}"),
            ("a vertical tab", "MIIB\u{0b}MIIB"),
        ] {
            let body_line = pem.lines().nth(1).unwrap().to_owned();
            let text = pem.replacen(&body_line, first_line, 1);

            let refused = parse(&text).unwrap_err();

            assert!(refused.contains("base64"), "{what}: {refused}");
        }
    }

    #[test]
    fn outside_the_blocks_only_blank_lines_are_allowed_and_a_vertical_tab_is_no_blank() {
        let pem = ca_pem();

        assert_eq!(parse(&format!(" \t\n{pem}\t \n\n")).unwrap().len(), 1);
        for text in [
            format!("\u{0b}\n{pem}"),
            format!("{pem}\u{a0}\n"),
            format!("x{pem}"),
        ] {
            assert!(parse(&text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn one_block_is_one_certificate_never_two_in_one_body() {
        let (first, second) = (ca_pem(), ca_pem());
        let der = |pem: &str| parse(pem).unwrap().remove(0);
        let two_in_one = [der(&first), der(&second)].concat();
        let body = base64::engine::general_purpose::STANDARD.encode(two_in_one);
        let text = format!("-----BEGIN CERTIFICATE-----\n{body}\n-----END CERTIFICATE-----\n");

        assert!(parse(&text).is_err());
    }

    // ---- the name constraints: the grammar of webpki ----

    fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
        let length = content.len();
        let mut der = vec![tag];
        match length {
            0..=127 => der.push(length as u8),
            128..=255 => der.extend([0x81, length as u8]),
            256..=0xFFFF => der.extend([0x82, (length >> 8) as u8, length as u8]),
            _ => panic!("a length of {length} cannot be encoded in two length bytes"),
        }
        der.extend_from_slice(content);

        der
    }

    /// The `GeneralSubtree` of the name with the tag `tag` and the contents `name`.
    fn subtree_of_name(tag: u8, name: &[u8]) -> Vec<u8> {
        tlv(0x30, &tlv(tag, name))
    }

    /// A name that suits the tag: eight bytes for an address, text for the rest.
    fn name_for(tag: u8) -> Vec<u8> {
        if tag & 0x1F == 7 {
            vec![10, 0, 0, 1, 255, 255, 255, 255]
        } else {
            b"ab".to_vec()
        }
    }

    const GOOD_TAGS: [u8; 9] = [0xA0, 0x81, 0x82, 0xA3, 0xA4, 0xA5, 0x86, 0x87, 0x88];

    #[test]
    fn a_name_is_read_by_the_exact_tag_of_its_type_as_webpki_reads_it() {
        for tag in GOOD_TAGS {
            let der = tlv(0xA0, &subtree_of_name(tag, &name_for(tag)));
            assert!(
                name_constraints_of(&der).is_ok(),
                "{tag:#04x} is the tag of its type"
            );

            // The same type with the constructed bit flipped is another encoding, and webpki
            // would fail on it.
            let flipped = tag ^ 0x20;
            let der = tlv(0xA0, &subtree_of_name(flipped, &name_for(flipped)));
            let refused = name_constraints_of(&der).unwrap_err();
            assert!(
                refused.contains("name constraints"),
                "{flipped:#04x}: {refused}"
            );
        }
        for tag in [
            0x89, 0xA9, 0x8A, 0x02, 0x04, 0x30, 0x9F, 0xBF, 0x00, 0xC1, 0x41,
        ] {
            let der = tlv(0xA0, &subtree_of_name(tag, b"ab"));
            assert!(
                name_constraints_of(&der).is_err(),
                "{tag:#04x} is no type of a name"
            );
        }
    }

    fn permitted(subtrees: &[Vec<u8>]) -> Vec<u8> {
        tlv(0xA0, &subtrees.concat())
    }

    fn excluded(subtrees: &[Vec<u8>]) -> Vec<u8> {
        tlv(0xA1, &subtrees.concat())
    }

    #[test]
    fn permitted_then_excluded_each_at_most_once_and_nothing_after_them() {
        let dns = subtree_of_name(0x82, b"lan");
        let [p, e] = [
            permitted(std::slice::from_ref(&dns)),
            excluded(std::slice::from_ref(&dns)),
        ];

        for (what, parts) in [
            ("permitted", vec![p.clone()]),
            ("excluded", vec![e.clone()]),
            ("permitted, excluded", vec![p.clone(), e.clone()]),
        ] {
            assert!(
                name_constraints_of(&parts.concat()).is_ok(),
                "{what} is read"
            );
        }
        // RFC 5280 forbids all three empty forms, and webpki would read them as no restriction
        // while the list showed that the root permits nothing: stricter here, so nothing opens.
        for (what, parts) in [
            ("an empty extension", vec![]),
            ("an empty permitted", vec![tlv(0xA0, &[])]),
            ("an empty excluded", vec![tlv(0xA1, &[])]),
            (
                "an empty permitted then an excluded",
                vec![tlv(0xA0, &[]), e.clone()],
            ),
            (
                "a permitted then an empty excluded",
                vec![p.clone(), tlv(0xA1, &[])],
            ),
            ("excluded before permitted", vec![e.clone(), p.clone()]),
            ("permitted twice", vec![p.clone(), p.clone()]),
            ("excluded twice", vec![e.clone(), e.clone()]),
            (
                "permitted, excluded, permitted",
                vec![p.clone(), e.clone(), p.clone()],
            ),
            (
                "a third tag after them",
                vec![p.clone(), e.clone(), tlv(0xA2, &[])],
            ),
            ("an unknown tag alone", vec![tlv(0xA2, &dns)]),
            ("an unknown tag first", vec![tlv(0xA2, &dns), p.clone()]),
            ("a primitive [0]", vec![tlv(0x80, &dns)]),
            ("junk after", vec![p.clone(), vec![0x00]]),
        ] {
            assert!(
                name_constraints_of(&parts.concat()).is_err(),
                "{what} is refused"
            );
        }
    }

    #[test]
    fn a_subtree_is_one_sequence_of_one_name_without_minimum_or_maximum() {
        let name = tlv(0x82, b"lan");
        let with_minimum = tlv(0x30, &[name.clone(), tlv(0x80, &[0])].concat());
        let with_maximum = tlv(0x30, &[name.clone(), tlv(0x81, &[1])].concat());
        let two_names = tlv(0x30, &[name.clone(), name.clone()].concat());

        for (what, subtree) in [
            ("a SET", tlv(0x31, &name)),
            ("a context tag", tlv(0xA0, &name)),
            ("a bare name", name.clone()),
            ("an empty sequence", tlv(0x30, &[])),
            ("a minimum", with_minimum),
            ("a maximum", with_maximum),
            ("two names", two_names),
        ] {
            let der = permitted(&[subtree]);
            assert!(name_constraints_of(&der).is_err(), "{what} is refused");
        }
    }

    #[test]
    fn lengths_are_minimal_definite_and_below_the_limit_of_webpki() {
        let wrap = |length_bytes: &[u8], content: &[u8]| -> Vec<u8> {
            let name = [&[0x82_u8][..], length_bytes, content].concat();
            tlv(0xA0, &tlv(0x30, &name))
        };
        let text = vec![b'a'; 200];
        // A long form for a length that fits the short one, with a leading zero byte, with an
        // indefinite length, or with three or four bytes (any such length is at least 0x10000,
        // webpki's limit) is not DER or too long.
        for (what, bytes) in [
            ("0x81 for 5", wrap(&[0x81, 5], b"aaaaa")),
            ("0x81 for 127", wrap(&[0x81, 127], &[b'a'; 127])),
            ("0x82 for 200", wrap(&[0x82, 0, 200], &text)),
            ("indefinite", wrap(&[0x80], b"aa")),
            ("0x83 for 5", wrap(&[0x83, 0, 0, 5], b"aaaaa")),
            ("0x84 for 5", wrap(&[0x84, 0, 0, 0, 5], b"aaaaa")),
            ("0xFF", wrap(&[0xFF], b"aa")),
        ] {
            assert!(name_constraints_of(&bytes).is_err(), "{what} is refused");
        }
        assert!(name_constraints_of(&wrap(&[0x81, 200], &text)).is_ok());
        assert!(name_constraints_of(&wrap(&[0x81, 128], &[b'a'; 128])).is_ok());
        assert!(name_constraints_of(&wrap(&[0x82, 1, 0], &vec![b'a'; 256])).is_ok());
    }

    #[test]
    fn a_length_of_webpkis_limit_or_more_is_refused() {
        let limit = Reader::LENGTH_LIMIT;
        assert_eq!(limit, 0xFFFF);

        let at_the_limit = tlv(0x82, &vec![b'a'; 0xFFFF]);
        let below = tlv(0x82, &vec![b'a'; 0xFFFE]);

        assert!(Reader::tlv(&at_the_limit).is_err());
        let (tag, content, rest) = Reader::tlv(&below).unwrap();
        assert_eq!((tag, content.len(), rest.len()), (0x82, 0xFFFE, 0));
    }

    #[test]
    fn an_element_longer_than_its_input_is_refused_never_a_panic() {
        for der in [
            vec![0xA0, 0x03, 0x30, 0x00],
            vec![0xA0, 0x02, 0x30, 0x01],
            vec![0xA0, 0x81],
            vec![0xA0],
            vec![0xA0, 0x82, 0x00],
            vec![0xA0, 0x04, 0x30, 0x02, 0x82, 0x01],
        ] {
            assert!(name_constraints_of(&der).is_err(), "{der:02x?}");
        }
    }

    #[test]
    fn an_address_is_exactly_eight_or_thirty_two_bytes() {
        for length in [0, 1, 4, 6, 7, 9, 12, 16, 24, 31, 33, 64] {
            let der = permitted(&[subtree_of_name(0x87, &vec![0xFF; length])]);
            assert!(name_constraints_of(&der).is_err(), "{length} bytes");
        }
        for length in [8, 32] {
            let der = permitted(&[subtree_of_name(0x87, &vec![0; length])]);
            assert!(name_constraints_of(&der).is_ok(), "{length} bytes");
        }
    }

    #[test]
    fn a_mask_that_is_no_prefix_is_refused_and_a_prefix_is_shown_as_one() {
        let prefix = subtree_of_name(0x87, &[192, 168, 0, 0, 255, 255, 0, 0]);
        let uri = subtree_of_name(0x86, b"https://example.com/");
        let der = [permitted(&[prefix]), excluded(&[uri])].concat();

        let constraints = name_constraints_of(&der).unwrap();

        assert_eq!(
            constraints.permitted,
            vec![subtree("ip_address", "192.168.0.0/16")]
        );
        assert_eq!(
            constraints.excluded,
            vec![subtree("uri", "https://example.com/")]
        );
        let v4 = |mask: [u8; 4]| [[10, 0, 0, 0], mask].concat();
        let v6 = |mask: [u8; 16]| {
            let mut address = vec![0x20, 1, 0xd, 0xb8];
            address.resize(16, 0);

            [address, mask.to_vec()].concat()
        };
        let mut gap_in_v6 = [0xFF; 16];
        gap_in_v6[7] = 0xFE;
        gap_in_v6[8] = 0x80;
        for (what, name) in [
            ("a gap in the middle", v4([255, 0, 255, 0])),
            ("a hole in a byte", v4([255, 255, 0xF7, 0])),
            ("ones after zeros", v4([0, 0, 0, 1])),
            ("an IPv6 mask with a gap", v6(gap_in_v6)),
        ] {
            let der = permitted(&[subtree_of_name(0x87, &name)]);
            let refused = name_constraints_of(&der).unwrap_err();
            assert!(refused.contains("mask"), "{what}: {refused}");
        }
        for (what, name) in [
            ("a full mask", v4([255, 255, 255, 255])),
            ("an empty mask", v4([0, 0, 0, 0])),
            ("a mask of 20 bits", v4([255, 255, 0xF0, 0])),
        ] {
            let der = permitted(&[subtree_of_name(0x87, &name)]);
            assert!(name_constraints_of(&der).is_ok(), "{what}");
        }
    }

    #[test]
    fn text_of_a_name_is_printable_ascii_and_nothing_else() {
        for tag in [0x81, 0x82, 0x86] {
            for (what, value) in [
                ("an escape", &b"a\x1bb"[..]),
                ("a carriage return", b"a\rb"),
                ("a line feed", b"a\nb"),
                ("a tab", b"a\tb"),
                ("a nul", b"a\0b"),
                ("a delete", b"a\x7fb"),
                ("a letter beyond ASCII", "a\u{e9}b".as_bytes()),
                ("bytes that are no UTF-8", b"a\xffb"),
            ] {
                let der = permitted(&[subtree_of_name(tag, value)]);
                let refused = name_constraints_of(&der).unwrap_err();
                assert!(
                    refused.contains("printable ASCII"),
                    "{tag:#04x} {what}: {refused}"
                );
            }
            // Every printable ASCII character, the space and `~` at its ends, and none: all
            // are read, and what looks like structure is only text.
            let all: Vec<u8> = (0x20..=0x7E).collect();
            for value in [&all[..], b"]; excluded: [", b""] {
                let der = permitted(&[subtree_of_name(tag, value)]);
                let constraints = name_constraints_of(&der).unwrap();
                assert_eq!(constraints.permitted[0].value.as_bytes(), value);
            }
        }
    }

    #[test]
    fn the_extension_as_webpki_hands_it_over_is_the_contents_without_a_header() {
        let name = subtree_of_name(0x82, b"lan");
        let contents = permitted(&[name]);

        // A sequence header around it would be a [0]-less element that no reader of webpki's
        // takes, and the reader does not skip it.
        assert!(name_constraints_of(&contents).is_ok());
        assert!(name_constraints_of(&tlv(0x30, &contents)).is_err());
    }

    // ---- the reader against the library ----

    /// A splitmix64 generator: deterministic, no dependency.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);

            z ^ (z >> 31)
        }

        fn below(&mut self, bound: u64) -> u64 {
            self.next() % bound
        }
    }

    /// The number of generated inputs of the differential test.
    const READER_CASES: u64 = 120_000;
    /// The seed of the whole run; the seed of case `n` is `READER_SEED + n`.
    const READER_SEED: u64 = 0x18_0000_0000_0001;

    /// Whether a length of `length` bytes' worth, written with `length_bytes` bytes after the
    /// tag, is the minimal DER form (x's own rule: the library does not check it).
    fn is_minimal(length: usize, length_bytes: usize) -> bool {
        match length {
            0..=0x7F => length_bytes == 1,
            0x80..=0xFF => length_bytes == 2,
            0x100..=0xFFFF => length_bytes == 3,
            _ => false,
        }
    }

    /// One input: bytes of 0 to 4, or a tag, a length, and contents. The length is one of the
    /// lengths around the edges, written in the minimal form or in the long form with 1, 2, 3
    /// or 4 length bytes (the low bytes of the big-endian value, so a value that does not fit is
    /// cut and the form is then also a different length), as the indefinite `0x80`, as `0xFF`,
    /// or cut short. The contents are whole, one byte short, followed by more, or a few bytes.
    fn reader_input(seed: u64) -> Vec<u8> {
        let mut rng = Rng(seed);
        if rng.below(8) == 0 {
            let length = rng.below(5) as usize;

            return (0..length).map(|_| rng.next() as u8).collect();
        }
        let tag = match rng.below(8) {
            0 => rng.next() as u8,
            1 => 0x1F,
            2 => 0x9F,
            3 => 0xBF,
            4 => 0xA0,
            5 => 0x82,
            _ => 0x30,
        };
        const EDGES: [usize; 16] = [
            0, 1, 2, 126, 127, 128, 129, 255, 256, 257, 0xFFFD, 0xFFFE, 0xFFFF, 0x1_0000, 0x1_0001,
            0x100_0000,
        ];
        let length = if rng.below(4) == 0 {
            rng.below(0x2_0000) as usize
        } else {
            EDGES[rng.below(EDGES.len() as u64) as usize]
        };
        let mut input = vec![tag];
        let wide = |input: &mut Vec<u8>, count: usize| {
            let bytes = (length as u64).to_be_bytes();
            input.extend_from_slice(&bytes[8 - count..]);
        };
        match rng.below(9) {
            0 if length < 128 => input.push(length as u8),
            0 | 1 => {
                input.push(0x81);
                wide(&mut input, 1);
            }
            2 => {
                input.push(0x82);
                wide(&mut input, 2);
            }
            3 => {
                input.push(0x83);
                wide(&mut input, 3);
            }
            4 => {
                input.push(0x84);
                wide(&mut input, 4);
            }
            5 => input.push(0x80),
            6 => input.push(0xFF),
            7 => {
                // The length bytes are cut short.
                input.push(0x80 | (1 + rng.below(4)) as u8);
                let cut = rng.below(3) as usize;
                input.extend(std::iter::repeat_n(0x01, cut));
            }
            _ => input.push(rng.below(128) as u8),
        }
        let held = match rng.below(4) {
            0 => length.saturating_sub(1),
            1 => length + rng.below(3) as usize,
            2 => rng.below(4) as usize,
            _ => length,
        }
        .min(0x1_0003);
        input.extend((0..held).map(|index| (index as u8) ^ 0x61));

        input
    }

    #[test]
    fn the_reader_agrees_with_the_header_parser_of_asn1_rs() {
        use asn1_rs::{Any, FromDer, Length};

        // (both accept, both refuse, x refuses a stricter case, high tag number).
        let mut counts = [0_u64; 4];
        for case in 0..READER_CASES {
            let seed = READER_SEED + case;
            let input = reader_input(seed);
            let context = format!(
                "seed {seed:#x}, input {:02x?}",
                &input[..input.len().min(12)]
            );
            // A panic of either reader is a failure that names the case, not a bare backtrace.
            let ours = std::panic::catch_unwind(|| Reader::tlv(&input))
                .unwrap_or_else(|_| panic!("x's reader panics, {context}"));
            let library =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Any::from_der(&input)))
                    .unwrap_or_else(|_| panic!("the library's reader panics, {context}"));

            // A tag of the high number form (low bits all ones) is a rule of x's: the reader
            // hands it on as one byte and `name_constraints_of` refuses it as no known tag.
            if input.first().is_some_and(|tag| tag & 0x1F == 0x1F) {
                if let Ok((tag, _, _)) = ours {
                    assert_eq!(tag, input[0], "{context}");
                }
                counts[3] += 1;
                continue;
            }
            match (ours, library) {
                (Ok((tag, content, rest)), Ok((library_rest, any))) => {
                    let header = any.header;
                    let library_tag = (header.class() as u8) << 6
                        | u8::from(header.constructed()) << 5
                        | u8::try_from(header.tag().0).unwrap();
                    assert_eq!(tag, library_tag, "tag, {context}");
                    assert_eq!(
                        Length::Definite(content.len()),
                        header.length(),
                        "length, {context}"
                    );
                    // The library takes a padded length and any size below its own limit, so the
                    // two rules of x's are checked here, on what x accepted.
                    let length_bytes = input.len() - rest.len() - content.len() - 1;
                    assert!(
                        is_minimal(content.len(), length_bytes),
                        "x accepts a length that is not minimal, {context}"
                    );
                    assert!(
                        content.len() < Reader::LENGTH_LIMIT,
                        "x accepts a length of the limit or more, {context}"
                    );
                    assert_eq!(content, any.data, "content, {context}");
                    assert_eq!(rest, library_rest, "rest, {context}");
                    assert_eq!(
                        input.len() - rest.len() - content.len(),
                        input.len() - library_rest.len() - any.data.len(),
                        "header size, {context}"
                    );
                    counts[0] += 1;
                }
                (Ok(_), Err(error)) => {
                    panic!("x accepts what the library refuses ({error}), {context}")
                }
                (Err(_), Err(_)) => counts[1] += 1,
                (Err(_), Ok((library_rest, any))) => {
                    // x refuses what the library takes only for a rule of its own: a length that
                    // is not minimal, or one of the limit of webpki or more.
                    let Length::Definite(length) = any.header.length() else {
                        panic!("the library takes an indefinite length, {context}");
                    };
                    let length_bytes = input.len() - library_rest.len() - any.data.len() - 1;
                    assert!(
                        !is_minimal(length, length_bytes) || length >= Reader::LENGTH_LIMIT,
                        "x refuses a minimal length below the limit, {context}"
                    );
                    counts[2] += 1;
                }
            }
        }
        assert!(
            counts.iter().all(|count| *count > 1000),
            "every kind of case is met: {counts:?}"
        );
        assert_eq!(counts.iter().sum::<u64>(), READER_CASES);
    }

    #[test]
    fn an_indefinite_length_is_refused_in_a_list_and_in_a_subtree() {
        let refused = "have name constraints that are bad DER: \
                       a length is no minimal definite length of up to two bytes";
        for der in [
            [
                0xA0, 0x80, 0x30, 0x05, 0x82, 0x03, 0x6C, 0x61, 0x6E, 0x00, 0x00,
            ]
            .as_slice(),
            [
                0xA0, 0x09, 0x30, 0x80, 0x82, 0x03, 0x6C, 0x61, 0x6E, 0x00, 0x00,
            ]
            .as_slice(),
        ] {
            assert_eq!(name_constraints_of(der).unwrap_err(), refused, "{der:02x?}");
        }
    }
}
