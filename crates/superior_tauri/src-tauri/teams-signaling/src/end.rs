#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndKind {
    Normal,
    Cancelled,
    Declined,
    NoAnswer,
    Unavailable,
    AnsweredElsewhere,
    Forwarded,
    MediaError,
    RoomClosed,
    Removed,
    Other,
}

const SUB_CODE_DECLINED: i64 = 10603;
const SUB_CODES_NO_ANSWER: [i64; 2] = [10408, 10486];
const SUB_CODES_ROOM_CLOSED: [i64; 2] = [4097, 5030];
const SUB_CODES_REMOVED: [i64; 2] = [5000, 5300];

pub fn classify_end(code: i64, sub_code: i64) -> EndKind {
    if SUB_CODES_ROOM_CLOSED.contains(&sub_code) {
        return EndKind::RoomClosed;
    }
    match code {
        0 if SUB_CODES_REMOVED.contains(&sub_code) => EndKind::Removed,
        0 => EndKind::Normal,
        487 => EndKind::Cancelled,
        603 => EndKind::Declined,
        408 => EndKind::NoAnswer,
        480 => EndKind::Unavailable,
        450 => EndKind::AnsweredElsewhere,
        451 | 452 => EndKind::Forwarded,
        410 => EndKind::MediaError,
        _ if sub_code == SUB_CODE_DECLINED => EndKind::Declined,
        _ if SUB_CODES_NO_ANSWER.contains(&sub_code) => EndKind::NoAnswer,
        _ => EndKind::Other,
    }
}
