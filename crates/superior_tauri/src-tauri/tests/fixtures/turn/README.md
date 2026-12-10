# Teste local de TURN

A fixture usa Pion TURN para executar uma implementação independente do cliente Rust. A escuta e as permissões aceitam apenas loopback. O processo usa credenciais de teste e uma porta UDP escolhida pelo sistema.

Em um terminal a partir de `crates/app-desktop/src-tauri`, inicie a fixture com Go:

```sh
(cd tests/fixtures/turn && go run .)
```

Copie o endereço da primeira linha para `SUPERIORTEAMS_TEST_TURN_ADDRESS` e execute em outro terminal:

```sh
SUPERIORTEAMS_TEST_TURN_ADDRESS=127.0.0.1:PORTA cargo test --test meeting_rtc rust_rtc_relays_audio_video_and_control_through_turn -- --ignored --exact
```

O teste exige rejeição da senha incorreta, candidatos exclusivamente do tipo `relay` nos dois SDPs e entrega de áudio, vídeo e controle. A fixture registra dois eventos `allocated` e dois `released`. Termine a fixture com Ctrl+C.
