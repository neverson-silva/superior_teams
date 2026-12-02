import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";

const commandSource = readFileSync(new URL("../../../src-tauri/src/commands/auth.rs", import.meta.url), "utf8");
const authSource = readFileSync(new URL("../../../src-tauri/src/infrastructure/security/auth_service.rs", import.meta.url), "utf8");

test("Microsoft sign-in uses a compact embedded Tauri window, not an external browser", () => {
  const start = commandSource.slice(commandSource.indexOf("pub async fn start_sign_in"), commandSource.indexOf("pub fn show_startup_splash_after_sign_in"));
  assert.match(start, /WebviewWindowBuilder::new/);
  assert.match(start, /WebviewUrl::External/);
  assert.match(start, /\.inner_size\(460\.0, 590\.0\)/);
  assert.doesNotMatch(start, /open_url|\.opener\(\)/);
});

test("embedded OAuth callback requires PKCE state before accepting its authorization code", () => {
  assert.match(authSource, /code_challenge_method.*S256/);
  assert.match(authSource, /callback_state != expected_state/);
  assert.match(authSource, /code_verifier/);
});
