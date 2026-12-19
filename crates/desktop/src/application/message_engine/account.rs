use super::*;

impl<R: MessageRemote> MessageEngine<R> {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn cached_profile_card(&self, user_id: String) -> Result<Option<String>, AppError> {
        self.database.cached_profile_card(user_id).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn save_profile_card(
        &self,
        user_id: String,
        details_json: String,
    ) -> Result<(), AppError> {
        self.database.save_profile_card(user_id, details_json).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn last_selected_chat_id(&self) -> Result<Option<String>, AppError> {
        self.database.last_selected_chat_id().await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn set_last_selected_chat_id(&self, chat_id: String) -> Result<(), AppError> {
        if chat_id.is_empty() || chat_id.len() > 512 || chat_id.chars().any(char::is_control) {
            return Err(AppError::new(
                "invalid_chat_id",
                "A conversa selecionada é inválida.",
            ));
        }
        self.database.set_last_selected_chat_id(chat_id).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn cached_profile_photos(
        &self,
        user_ids: Vec<String>,
    ) -> Result<std::collections::HashMap<String, Option<String>>, AppError> {
        self.database.cached_profile_photos(user_ids).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn save_profile_photos(
        &self,
        photos: std::collections::HashMap<String, Option<String>>,
    ) -> Result<(), AppError> {
        self.database.save_profile_photos(photos).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn save_account_profile_photos(
        &self,
        account_id: String,
        photos: std::collections::HashMap<String, Option<String>>,
    ) -> Result<(), AppError> {
        self.database
            .save_account_profile_photos(account_id, photos)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn account_profile_photo_hydration_complete(
        &self,
        account_id: String,
    ) -> Result<bool, AppError> {
        self.database
            .account_profile_photo_hydration_complete(account_id)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn mark_account_profile_photo_hydration_complete(
        &self,
        account_id: String,
    ) -> Result<bool, AppError> {
        self.database
            .mark_account_profile_photo_hydration_complete(account_id)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn cached_presence(
        &self,
        user_ids: Vec<String>,
    ) -> Result<Vec<crate::infrastructure::local::database::CachedPresence>, AppError> {
        self.database
            .cached_presence(
                user_ids,
                crate::infrastructure::local::database::PRESENCE_DISPLAY_MAX_AGE_MS,
            )
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn save_presence(
        &self,
        snapshots: Vec<crate::infrastructure::local::database::CachedPresence>,
    ) -> Result<(), AppError> {
        self.database.save_presence(snapshots).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn save_realtime_presence(
        &self,
        snapshots: Vec<crate::infrastructure::local::database::CachedPresence>,
    ) -> Result<(), AppError> {
        self.database.save_realtime_presence(snapshots).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn save_interactive_presence(
        &self,
        snapshots: Vec<crate::infrastructure::local::database::CachedPresence>,
    ) -> Result<(), AppError> {
        self.database.save_interactive_presence(snapshots).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn has_local_account_identity(&self) -> Result<bool, AppError> {
        Ok(self.local_account_id().await?.is_some())
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn local_account_id(&self) -> Result<Option<String>, AppError> {
        if let Some(id) = self.display_user_id.read().await.clone() {
            return Ok(Some(id));
        }
        let id = self.database.current_user_id().await?;
        if let Some(found) = id.as_ref().filter(|value| !value.is_empty()) {
            *self.display_user_id.write().await = Some(found.clone());
        }
        Ok(id)
    }

    /// Confirms and persists the signed-in account ID before account-scoped
    /// caches are read or written. This is normally a local no-op after auth.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn ensure_current_user_id(&self) -> Result<String, AppError> {
        self.validate_current_user().await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn cached_current_user_profile(
        &self,
    ) -> Result<Option<CurrentUserProfile>, AppError> {
        let Some(profile) = self.database.cached_current_user_profile().await? else {
            return Ok(None);
        };
        let current_user_id = self.database.current_user_id().await?;
        Ok(current_user_id
            .as_deref()
            .is_some_and(|id| same_user(id, &profile.id))
            .then_some(profile))
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn save_current_user_profile(
        &self,
        profile: CurrentUserProfile,
    ) -> Result<(), AppError> {
        let Some(current_user_id) = self.database.current_user_id().await? else {
            return Err(AppError::new(
                "account_identity_missing",
                "O identificador da conta precisa ser confirmado antes de salvar o perfil local.",
            ));
        };
        if !same_user(&current_user_id, &profile.id) {
            return Err(AppError::new(
                "account_identity_mismatch",
                "O perfil recebido não pertence à conta local atual.",
            ));
        }
        self.database.save_current_user_profile(profile).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn current_display_user_id(&self) -> Result<String, AppError> {
        self.display_user().await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(super) async fn display_user(&self) -> Result<String, AppError> {
        if let Some(id) = self.display_user_id.read().await.clone() {
            return Ok(id);
        }
        let id = self.database.current_user_id().await?.unwrap_or_default();
        if !id.is_empty() {
            *self.display_user_id.write().await = Some(id.clone());
        }
        Ok(id)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn reset_display_user(&self) {
        *self.display_user_id.write().await = None;
    }
}
