//! Sample mail shown until the sync engine exists.

use moth_core::model::{Address, Folder, Message, MessageId};

const DAY: i64 = 86_400;
// 2026-12-24 09:00 UTC
const NOW: i64 = 1_798_102_800;

#[allow(clippy::type_complexity)]
pub fn messages(accounts: &[String]) -> Vec<Message> {
    let first = accounts.first().cloned().unwrap_or_else(|| "iCloud".into());
    let second = accounts.get(1).cloned().unwrap_or_else(|| "cyon".into());

    let rows: [(&str, &str, &str, &str, i64, Folder, bool, &str); 9] = [
        (
            &first,
            "Zoe Keller",
            "zoe@example.ch",
            "Climbing on Saturday?",
            0,
            Folder::Inbox,
            false,
            "Hey,\n\nthe weather looks good for Saturday. Shall we go to the gym in the morning and head outside if it stays dry?\n\nZoe",
        ),
        (
            &first,
            "SBB",
            "noreply@sbb.example",
            "Your ticket Zurich - Bern",
            1,
            Folder::Inbox,
            true,
            "Thank you for your purchase.\n\nYour ticket is valid on 27 December 2026.\n\nHave a good trip.",
        ),
        (
            &second,
            "Hosting Support",
            "support@hosting.example",
            "Your domain renews in 30 days",
            2,
            Folder::Inbox,
            false,
            "Hello,\n\nyour domain will renew automatically in 30 days. No action is needed if your payment details are up to date.",
        ),
        (
            &first,
            "Zoe Keller",
            "zoe@example.ch",
            "Photos from the hike",
            4,
            Folder::Inbox,
            true,
            "Here are the photos from last weekend. The one at the lake is my favourite.\n\nZoe",
        ),
        (
            &second,
            "Luca Meier",
            "luca@example.ch",
            "Project draft",
            5,
            Folder::Inbox,
            true,
            "Hi,\n\nI attached the first draft. Let me know what you think before Friday.\n\nLuca",
        ),
        (
            &first,
            "Zoe Keller",
            "zoe@example.ch",
            "Re: Dinner",
            9,
            Folder::Inbox,
            true,
            "Sounds great, see you at 7.",
        ),
        (
            &first,
            "Me",
            "me@example.ch",
            "Re: Climbing on Saturday?",
            0,
            Folder::Sent,
            true,
            "Yes, count me in.",
        ),
        (
            &second,
            "Luca Meier",
            "luca@example.ch",
            "Invoice",
            12,
            Folder::Flagged,
            true,
            "Please find the invoice attached.",
        ),
        (
            &first,
            "Newsletter",
            "news@example.com",
            "Weekly digest",
            20,
            Folder::Trash,
            true,
            "This week in review.",
        ),
    ];

    rows.into_iter()
        .enumerate()
        .map(
            |(i, (account, name, email, subject, days_ago, folder, seen, body))| Message {
                id: MessageId(i as u64),
                account: account.to_owned(),
                // Flagged is a view over flagged mail, not a server folder.
                folder: if folder == Folder::Flagged {
                    Folder::Inbox
                } else {
                    folder
                },
                from: Address {
                    name: Some(name.into()),
                    email: email.into(),
                },
                message_id: None,
                subject: subject.into(),
                date: NOW - days_ago * DAY - i as i64 * 3_600,
                seen,
                flagged: folder == Folder::Flagged,
                body: body.into(),
                ..Message::default()
            },
        )
        .collect()
}
