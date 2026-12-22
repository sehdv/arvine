//! Pure view-model for a pane's inbox list in the barn drawer.
use arvine_mux::mailbox::{MailMessage, MessageId};
use arvine_mux::workspace::PaneId;

/// Characters of the body shown in a list row.
pub const PREVIEW_CHARS: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailRow {
    pub id: MessageId,
    pub from: PaneId,
    pub subject: String,
    pub preview: String,
    pub unread: bool,
}

/// First non-blank line of `body`, cut to `PREVIEW_CHARS` characters with an ellipsis.
pub fn preview(body: &str) -> String {
    let line = body.lines().map(str::trim).find(|l| !l.is_empty());
    let line = line.unwrap_or("");
    if line.chars().count() <= PREVIEW_CHARS {
        return line.to_string();
    }
    let cut: String = line.chars().take(PREVIEW_CHARS).collect();
    format!("{}…", cut.trim_end())
}

/// Inbox rows for `pane`, newest first. Only messages addressed to the pane are listed.
pub fn rows(mailbox: &[MailMessage], pane: PaneId) -> Vec<MailRow> {
    mailbox
        .iter()
        .rev()
        .filter(|m| m.is_addressed_to(pane))
        .map(|m| MailRow {
            id: m.id,
            from: m.from_pane,
            subject: m.subject.clone().unwrap_or_default(),
            preview: preview(&m.body),
            unread: m.is_unread_for(pane),
        })
        .collect()
}

pub fn unread_count(rows: &[MailRow]) -> usize {
    rows.iter().filter(|r| r.unread).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use arvine_mux::mailbox::MailRecipient;
    use std::collections::BTreeSet;

    fn msg(
        id: u64,
        from: PaneId,
        to: MailRecipient,
        body: &str,
        read_by: &[PaneId],
    ) -> MailMessage {
        MailMessage {
            id,
            workspace_id: 1,
            from_pane: from,
            to,
            subject: id.is_multiple_of(2).then(|| format!("s{id}")),
            body: body.to_string(),
            read_by: read_by.iter().copied().collect::<BTreeSet<_>>(),
        }
    }

    #[test]
    fn lists_only_own_mail_newest_first_with_unread_flags() {
        let mb = [
            msg(1, 2, MailRecipient::Pane(1), "hello", &[]),
            msg(2, 2, MailRecipient::Pane(3), "not mine", &[]),
            msg(3, 3, MailRecipient::All, "all hands", &[1]),
            msg(4, 1, MailRecipient::All, "my own broadcast", &[]),
        ];
        let r = rows(&mb, 1);
        assert_eq!(r.iter().map(|r| r.id).collect::<Vec<_>>(), [3, 1]);
        assert!(!r[0].unread && r[1].unread);
        assert_eq!(unread_count(&r), 1);
        assert_eq!(r[1].subject, "");
        assert_eq!(r[1].from, 2);
    }

    #[test]
    fn preview_takes_first_line_and_truncates_on_chars() {
        assert_eq!(preview("\n  \n first \nsecond"), "first");
        assert_eq!(preview(""), "");
        let long = "é".repeat(PREVIEW_CHARS + 5);
        let p = preview(&long);
        assert_eq!(p.chars().count(), PREVIEW_CHARS + 1);
        assert!(p.ends_with('…'));
        assert_eq!(
            preview(&"x".repeat(PREVIEW_CHARS)).chars().count(),
            PREVIEW_CHARS
        );
    }

    #[test]
    fn empty_mailbox_gives_no_rows() {
        assert!(rows(&[], 1).is_empty());
    }
}
