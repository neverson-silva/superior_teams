use super::*;

pub(super) fn load_call_history(mut this: Pin<&mut backend_model::AppBackend>) {
    this.as_mut().set_call_history_busy(true);
    this.as_mut().set_call_history_issue(String::new());
    if this.rust().auth_state != super::AUTHENTICATED {
        this.as_mut().set_call_history_busy(false);
        this.as_mut().set_call_history_issue(String::from(
            "Entre na sua conta do Teams para consultar as chamadas.",
        ));
        return;
    }
    let generation = this.rust().call_history_generation.clone();
    let expected_generation = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    let startup_generation = this.rust().startup_generation.clone();
    let expected_startup_generation = startup_generation.load(Ordering::Acquire);
    let auth = this.rust().auth.clone();
    let dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_call_history_busy(false);
        this.as_mut()
            .set_call_history_issue(String::from("O serviço de chamadas ainda não está pronto."));
        return;
    };
    runtime.spawn(async move {
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(45),
            StartupData::new(auth).call_history(),
        )
        .await
        .map_err(|_| {
            AppError::new(
                "teams_call_history_timeout",
                "O histórico de chamadas demorou para responder. Tente atualizar novamente.",
            )
        })
        .and_then(|result| result);
        let _ = dispatcher.queue(move |mut object| {
            if generation.load(Ordering::Acquire) != expected_generation
                || startup_generation.load(Ordering::Acquire) != expected_startup_generation
            {
                return;
            }
            object.as_mut().set_call_history_busy(false);
            match result {
                Ok(entries) => {
                    let json = serde_json::to_string(&entries).unwrap_or_else(|_| "[]".into());
                    object.as_mut().set_call_history_json(json);
                    object.as_mut().set_call_history_issue(String::new());
                }
                Err(error) => object.as_mut().set_call_history_issue(error.message),
            }
        });
    });
}
