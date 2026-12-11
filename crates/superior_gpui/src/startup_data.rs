//! Compatibility exports for the Teams remote adapter.

pub(crate) use crate::infrastructure::remote::teams::outgoing_image_content_type;
pub use crate::infrastructure::remote::teams::{
    StartupBootstrap, StartupData, TeamsMediaTokenCache, chat_avatar_ids, chat_avatar_ids_all,
    chat_avatar_ids_with_current_user, chat_custom_avatars_json, chat_presence_ids,
    chat_presence_ids_with_current_user, chat_profile_photo_updates_json,
    chat_profiles_for_members_json, chat_profiles_json, chat_profiles_json_with_current_user,
    conversations_json, is_meeting_conversation, messages_json, presence_updates_json,
};
