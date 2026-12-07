//! Reading a raw message: its headers, bodies and attachments, as the PHP package sorts them.

use std::collections::{BTreeMap, BTreeSet};

use bytes::Bytes;
use laravel::time::Timestamp;
use mail_parser::{AddressList, HeaderForm, MessageParser, MessagePart, MessageRef, PartKind};

use crate::address::Address;
use crate::attachment::{self, Attachment};
use crate::config::{Options, Security};

/// What a raw message holds, read once.
#[derive(Debug, Clone, Default)]
pub(crate) struct Parsed {
    pub(crate) subject: String,
    pub(crate) from: Vec<Address>,
    pub(crate) to: Vec<Address>,
    pub(crate) cc: Vec<Address>,
    pub(crate) bcc: Vec<Address>,
    pub(crate) reply_to: Vec<Address>,
    pub(crate) sender: Vec<Address>,
    pub(crate) date: Option<Timestamp>,
    pub(crate) message_id: Option<String>,
    pub(crate) in_reply_to: Vec<String>,
    pub(crate) references: Vec<String>,
    /// Every header field, in order: its name as written and its value, unfolded and decoded.
    pub(crate) headers: Vec<(String, String)>,
    /// `text`, `html`, and the subtypes of other text bodies.
    pub(crate) bodies: BTreeMap<String, String>,
    pub(crate) attachments: Vec<Attachment>,
    pub(crate) priority: Option<u8>,
    /// The sender addresses, when they disagree.
    pub(crate) spoofed: Option<Vec<String>>,
    /// Where the body starts in the raw message.
    pub(crate) body_offset: usize,
}

/// Read a raw message, or only its header.
pub(crate) fn parse(raw: &[u8], options: &Options, security: &Security) -> Parsed {
    let Some(message) = MessageParser::new().parse(raw) else {
        return Parsed::default();
    };
    let root = message.root();

    let mut parsed = Parsed {
        subject: root.subject().unwrap_or_default().to_owned(),
        from: addresses(root.from()),
        to: addresses(root.to()),
        cc: addresses(root.cc()),
        bcc: addresses(root.bcc()),
        reply_to: addresses(root.reply_to()),
        sender: addresses(root.sender()),
        date: root
            .date()
            .and_then(|date| Timestamp::from_second(date.to_timestamp()).ok()),
        message_id: root.message_id().map(str::to_owned),
        in_reply_to: root
            .in_reply_to()
            .map(|ids| ids.iter().map(str::to_owned).collect())
            .unwrap_or_default(),
        references: root
            .references()
            .map(|ids| ids.iter().map(str::to_owned).collect())
            .unwrap_or_default(),
        headers: root
            .headers()
            .into_iter()
            .map(|header| (header.raw_name().to_owned(), text(header.raw_value())))
            .collect(),
        body_offset: usize::try_from(root.root_part().offset_body()).unwrap_or(raw.len()),
        ..Parsed::default()
    };

    parsed.priority = parsed
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("X-Priority"))
        .and_then(|(_, value)| value.trim().chars().next())
        .and_then(|digit| digit.to_digit(10))
        .and_then(|digit| u8::try_from(digit).ok())
        .filter(|priority| (1..=5).contains(priority));

    if security.detect_spoofing {
        parsed.spoofed = spoofed(
            &parsed,
            root.return_path()
                .map(|ids| ids.iter().map(str::to_owned).collect()),
        );
    }

    sort_parts(&root, &mut parsed, options, security);
    parsed
}

/// The decoded text of a header field's raw value.
pub(crate) fn text(raw_value: &[u8]) -> String {
    HeaderForm::Text
        .parse(raw_value)
        .value()
        .as_text()
        .map(|text| text.trim().to_owned())
        .unwrap_or_else(|| String::from_utf8_lossy(raw_value).trim().to_owned())
}

fn addresses(list: Option<AddressList<'_>>) -> Vec<Address> {
    list.map(|list| {
        list.mailboxes()
            .map(|mailbox| Address::new(mailbox.name(), mailbox.address().unwrap_or_default()))
            .filter(|address| !address.full.is_empty())
            .collect()
    })
    .unwrap_or_default()
}

/// The addresses of the headers that name a sender, when they name more than one: the PHP
/// package's check, counting each address once.
fn spoofed(parsed: &Parsed, return_path: Option<Vec<String>>) -> Option<Vec<String>> {
    let mut senders = BTreeSet::new();
    for address in parsed
        .from
        .iter()
        .chain(&parsed.reply_to)
        .chain(&parsed.sender)
    {
        if !address.mail.is_empty() {
            senders.insert(address.mail.to_lowercase());
        }
    }
    for path in return_path.into_iter().flatten() {
        let path = path.trim().trim_matches(['<', '>']).to_lowercase();
        if !path.is_empty() {
            senders.insert(path);
        }
    }
    for (name, value) in &parsed.headers {
        if name.eq_ignore_ascii_case("Envelope-From") {
            let value = value.trim().trim_matches(['<', '>']).to_lowercase();
            if !value.is_empty() {
                senders.insert(value);
            }
        }
    }
    (senders.len() > 1).then(|| senders.into_iter().collect())
}

/// Sort the leaf parts into bodies and attachments, by the PHP package's rules: a text part
/// is a body unless it has a name or a disposition from `dispositions`, and an inline part
/// without a name or a `Content-ID` is a body too.
fn sort_parts(
    message: &MessageRef<'_>,
    parsed: &mut Parsed,
    options: &Options,
    security: &Security,
) {
    let mut number = 0;
    for part in message.parts() {
        if matches!(part.kind(), PartKind::Multipart) {
            continue;
        }
        let part_number = number;
        number += 1;

        if let PartKind::Message(_) = part.kind() {
            parsed
                .attachments
                .push(attachment(&part, part_number, security));
            continue;
        }

        let content_type = part.content_type();
        let subtype = content_type
            .as_ref()
            .and_then(|content_type| content_type.subtype())
            .map(str::to_lowercase);
        let disposition = part
            .content_disposition()
            .map(|disposition| disposition.ctype().to_lowercase());
        let filename = part
            .content_disposition()
            .and_then(|disposition| disposition.attribute("filename"));
        let name = content_type
            .as_ref()
            .and_then(|content_type| content_type.attribute("name"));
        let content_id = part.content_id();

        let listed = disposition
            .as_ref()
            .is_some_and(|disposition| options.dispositions.contains(disposition));
        let text_like = subtype
            .as_deref()
            .is_none_or(|subtype| subtype == "plain" || subtype == "html");
        let is_body = (!listed && text_like && filename.is_none() && name.is_none())
            || (disposition.as_deref() == Some("inline")
                && filename.is_none()
                && name.is_none()
                && content_id.is_none());

        if is_body {
            let key = match subtype.as_deref() {
                None | Some("plain" | "") => "text".to_owned(),
                Some(other) => other.to_owned(),
            };
            // The line break that ends a part belongs to the message, not to the body, as the
            // PHP package trims it too.
            let content = part
                .text()
                .map(|text| text.into_owned())
                .unwrap_or_else(|| String::from_utf8_lossy(&part.decoded()).into_owned())
                .trim_end_matches(['\r', '\n'])
                .to_owned();
            parsed
                .bodies
                .entry(key)
                .and_modify(|body| {
                    if !content.is_empty() {
                        if !body.is_empty() {
                            body.push('\n');
                        }
                        body.push_str(&content);
                    }
                })
                .or_insert(content);
        } else {
            let attachment = attachment(&part, part_number, security);
            if attachment.size > 0 {
                parsed.attachments.push(attachment);
            }
        }
    }
}

fn attachment(part: &MessagePart<'_>, part_number: usize, security: &Security) -> Attachment {
    let content: Bytes = Bytes::from(part.decoded().into_owned());
    let hash = format!("{:08x}", attachment::crc32c(part.raw()));
    let content_type = part.content_type();
    let major = content_type.as_ref().map_or_else(
        || "text".to_owned(),
        |content_type| content_type.ctype().to_lowercase(),
    );
    let subtype = content_type
        .as_ref()
        .and_then(|content_type| content_type.subtype())
        .map_or_else(|| "plain".to_owned(), str::to_lowercase);
    let kind = match major.as_str() {
        "message" | "application" | "audio" | "image" | "video" | "model" | "text"
        | "multipart" => major.clone(),
        _ => "other".to_owned(),
    };

    let clean = |name: &str| {
        if security.sanitize_filenames {
            attachment::sanitize(name)
        } else {
            name.to_owned()
        }
    };
    let description = part.content_description().map(str::to_owned);
    let filename = part
        .content_disposition()
        .and_then(|disposition| disposition.attribute("filename"))
        .map(clean)
        .filter(|name| !name.is_empty());
    let mut name = content_type
        .as_ref()
        .and_then(|content_type| content_type.attribute("name"))
        .map(clean)
        .filter(|name| !name.is_empty());
    if kind == "message" && name.is_none() && filename.is_none() {
        name = Some(description.clone().unwrap_or_else(|| subtype.clone()));
    }
    // Each name falls back to the other, then to the hash.
    let (name, filename) = match (name, filename) {
        (Some(name), Some(filename)) => (name, filename),
        (Some(name), None) => (name.clone(), name),
        (None, Some(filename)) => (filename.clone(), filename),
        (None, None) => (hash.clone(), hash.clone()),
    };

    let header = |field: &str| {
        part.headers()
            .into_iter()
            .find(|header| header.raw_name().eq_ignore_ascii_case(field))
            .map(|header| text(header.raw_value()))
    };
    let content_id = header("Content-ID");
    let id = content_id
        .as_deref()
        .map(|id| id.trim().trim_matches(['<', '>']).to_owned())
        .or_else(|| header("X-Attachment-Id"))
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| hash.clone());

    Attachment {
        id,
        content_id,
        name,
        filename,
        content_type: format!("{major}/{subtype}"),
        kind,
        disposition: part
            .content_disposition()
            .map(|disposition| disposition.ctype().to_lowercase()),
        description,
        size: content.len(),
        part_number,
        hash,
        content,
        sanitize: security.sanitize_filenames,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(raw: &str) -> Parsed {
        parse(raw.as_bytes(), &Options::default(), &Security::default())
    }

    #[test]
    fn headers_are_decoded() {
        let parsed = read(concat!(
            "From: =?UTF-8?Q?Ren=C3=A9e_Dupont?= <renee@example.fr>\r\n",
            "To: Jane <jane@example.com>, john@example.com\r\n",
            "Cc: Team: a@example.com, b@example.com;\r\n",
            "Subject: =?ISO-8859-1?Q?Caf=E9?= au lait =?UTF-8?B?4piV?=\r\n",
            "Date: Mon, 7 Dec 2026 10:00:00 +0100\r\n",
            "Message-ID: <abc@example.fr>\r\n",
            "In-Reply-To: <parent@example.com>\r\n",
            "References: <root@example.com>\r\n <parent@example.com>\r\n",
            "X-Priority: 1 (Highest)\r\n",
            "X-Custom: =?UTF-8?B?w7xiZXI=?=\r\n",
            "\r\n",
            "Hello\r\n",
        ));

        assert_eq!(parsed.subject, "Café au lait ☕");
        assert_eq!(parsed.from[0].personal, "Renée Dupont");
        assert_eq!(parsed.from[0].mail, "renee@example.fr");
        assert_eq!(parsed.to.len(), 2);
        assert_eq!(parsed.to[1].full, "john@example.com");
        assert_eq!(parsed.cc.len(), 2, "group members are listed");
        assert_eq!(
            parsed.date.map(|date| date.as_second()),
            Some(1_796_634_000)
        );
        assert_eq!(parsed.message_id.as_deref(), Some("abc@example.fr"));
        assert_eq!(parsed.in_reply_to, ["parent@example.com"]);
        assert_eq!(
            parsed.references,
            ["root@example.com", "parent@example.com"]
        );
        assert_eq!(parsed.priority, Some(1));
        assert!(
            parsed
                .headers
                .iter()
                .any(|(name, value)| name == "X-Custom" && value == "über")
        );
        assert_eq!(parsed.bodies.get("text").map(String::as_str), Some("Hello"));
        assert!(parsed.spoofed.is_none());
    }

    #[test]
    fn alternative_bodies_and_attachments_are_sorted() {
        let parsed = read(concat!(
            "Subject: Report\r\n",
            "Content-Type: multipart/mixed; boundary=\"outer\"\r\n",
            "\r\n",
            "--outer\r\n",
            "Content-Type: multipart/alternative; boundary=\"inner\"\r\n",
            "\r\n",
            "--inner\r\n",
            "Content-Type: text/plain; charset=iso-8859-1\r\n",
            "Content-Transfer-Encoding: quoted-printable\r\n",
            "\r\n",
            "Gr=FC=DFe\r\n",
            "--inner\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "\r\n",
            "<p>Gr\u{fc}\u{df}e <img src=\"cid:logo@example.com\"></p>\r\n",
            "--inner--\r\n",
            "--outer\r\n",
            "Content-Type: image/png; name=\"logo.png\"\r\n",
            "Content-Disposition: inline; filename=\"logo.png\"\r\n",
            "Content-ID: <logo@example.com>\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "iVBORw0KGgo=\r\n",
            "--outer\r\n",
            "Content-Type: application/pdf\r\n",
            "Content-Disposition: attachment; filename*=UTF-8''Rechnung%20M%C3%A4rz.pdf\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "JVBERi0xLjQK\r\n",
            "--outer--\r\n",
        ));

        assert_eq!(parsed.bodies.get("text").map(String::as_str), Some("Grüße"));
        assert!(parsed.bodies["html"].contains("cid:logo@example.com"));
        assert_eq!(parsed.attachments.len(), 2);

        let logo = &parsed.attachments[0];
        assert_eq!(logo.id, "logo@example.com");
        assert_eq!(logo.name, "logo.png");
        assert_eq!(logo.content_type, "image/png");
        assert_eq!(logo.kind, "image");
        assert_eq!(logo.disposition.as_deref(), Some("inline"));
        assert_eq!(&logo.content[..], b"\x89PNG\r\n\x1a\n");

        let pdf = &parsed.attachments[1];
        assert_eq!(pdf.filename, "Rechnung März.pdf");
        assert_eq!(pdf.name, "Rechnung März.pdf");
        assert_eq!(pdf.kind, "application");
        assert_eq!(&pdf.content[..], b"%PDF-1.4\n");
        assert_eq!(pdf.id, pdf.hash, "without a Content-ID the hash is the ID");
    }

    #[test]
    fn a_text_part_with_a_name_is_an_attachment() {
        let parsed = read(concat!(
            "Content-Type: multipart/mixed; boundary=\"b\"\r\n",
            "\r\n",
            "--b\r\n",
            "Content-Type: text/plain\r\n",
            "\r\n",
            "Body\r\n",
            "--b\r\n",
            "Content-Type: text/plain; name=\"notes.txt\"\r\n",
            "\r\n",
            "Notes\r\n",
            "--b\r\n",
            "Content-Type: text/csv\r\n",
            "\r\n",
            "a,b\r\n",
            "--b--\r\n",
        ));

        assert_eq!(parsed.bodies.get("text").map(String::as_str), Some("Body"));
        assert_eq!(parsed.attachments.len(), 2);
        assert_eq!(parsed.attachments[0].name, "notes.txt");
        assert_eq!(
            parsed.attachments[0].filename, "notes.txt",
            "the name stands in for the file name"
        );
        assert_eq!(parsed.attachments[1].content_type, "text/csv");
        assert_eq!(parsed.attachments[1].filename, parsed.attachments[1].hash);
    }

    #[test]
    fn an_attached_message_is_an_attachment() {
        let parsed = read(concat!(
            "Content-Type: multipart/mixed; boundary=\"b\"\r\n",
            "\r\n",
            "--b\r\n",
            "Content-Type: text/plain\r\n",
            "\r\n",
            "See below\r\n",
            "--b\r\n",
            "Content-Type: message/rfc822\r\n",
            "Content-Description: The original\r\n",
            "\r\n",
            "Subject: Original\r\n",
            "\r\n",
            "Inner body\r\n",
            "--b--\r\n",
        ));

        assert_eq!(
            parsed.bodies.get("text").map(String::as_str),
            Some("See below")
        );
        let attached = &parsed.attachments[0];
        assert_eq!(attached.kind, "message");
        assert_eq!(attached.name, "The original");
        assert!(attached.content.starts_with(b"Subject: Original"));
    }

    #[test]
    fn senders_that_disagree_are_noticed() {
        let parsed = read(concat!(
            "From: ceo@example.com\r\n",
            "Reply-To: attacker@example.net\r\n",
            "Subject: Wire transfer\r\n",
            "\r\n",
            "Now.\r\n",
        ));
        assert_eq!(
            parsed.spoofed,
            Some(vec![
                "attacker@example.net".to_owned(),
                "ceo@example.com".to_owned()
            ])
        );

        let same = read("From: Jane <jane@example.com>\r\nReply-To: JANE@example.com\r\n\r\nx");
        assert!(
            same.spoofed.is_none(),
            "the same address twice isn't spoofing"
        );
    }

    #[test]
    fn non_utf8_charsets_are_converted() {
        let mut raw = b"Subject: =?GBK?B?1tDOxA==?=\r\nContent-Type: text/plain; charset=gbk\r\nContent-Transfer-Encoding: 8bit\r\n\r\n".to_vec();
        raw.extend_from_slice(&[0xC4, 0xE3, 0xBA, 0xC3]);
        let parsed = parse(&raw, &Options::default(), &Security::default());

        assert_eq!(parsed.subject, "中文");
        assert_eq!(parsed.bodies.get("text").map(String::as_str), Some("你好"));
    }
}
