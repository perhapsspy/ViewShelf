/* Archive password prompt + retry loop. */
// <imports>
import { t } from './i18n.js';
import { $, hooks, settings } from './state.js';
import { saveSettings, toast } from './util.js';
// </imports>

/* ---------- archive passwords ----------
   Backend rejects with "PASSWORD_REQUIRED..." / "PASSWORD_WRONG..."
   when an archive needs a password it doesn't have (or the session /
   remembered ones don't fit). Prompt, submitPassword, retry the same
   operation; loop until it works or the user cancels. */
export class PasswordCancelled extends Error {
  constructor() { super('PASSWORD_CANCELLED'); this.name = 'PasswordCancelled'; }
}
export let passwordPromptOpen = false;
export let passwordPromptChain = Promise.resolve();
export function promptPassword({ wrong, label }) {
  // Serialize: page extraction and an open could race to prompt.
  const run = () => new Promise((resolve) => {
    passwordPromptOpen = true;
    const overlay = $('passwordOverlay');
    const input = $('passwordInput');
    const remember = $('passwordRemember');
    $('passwordMessage').textContent = t(
      wrong ? 'password.wrong' : 'password.required',
      { label: label ? ` (${label})` : '' });
    input.value = '';
    remember.checked = !!settings.rememberPasswords;
    overlay.classList.remove('hidden');
    input.focus();
    const done = (value) => {
      overlay.classList.add('hidden');
      passwordPromptOpen = false;
      $('passwordSubmitBtn').onclick = null;
      $('passwordCancelBtn').onclick = null;
      input.onkeydown = null;
      resolve(value);
    };
    $('passwordSubmitBtn').onclick = () => {
      if (input.value) done({ password: input.value, remember: remember.checked });
      else {
        $('passwordMessage').textContent = t('password.empty');
        input.focus();
      }
    };
    $('passwordCancelBtn').onclick = () => done(null);
    input.onkeydown = (e) => {
      if (e.key === 'Enter') $('passwordSubmitBtn').click();
      else if (e.key === 'Escape') done(null);
      e.stopPropagation();
    };
  });
  passwordPromptChain = passwordPromptChain.then(run, run);
  return passwordPromptChain;
}
export async function rememberPassword(pw, rememberChoice) {
  if (!rememberChoice) return;
  // Backend stores it DPAPI-wrapped; plaintext never enters settings.
  try {
    await saveSettings({ rememberPasswords: true });
    await window.viewer.rememberPassword(pw);
  } catch {
    toast(t('password.rememberFailed'));
  }
}
/* Run fn(); on a password error prompt and retry. Throws
   PasswordCancelled when the user backs out. hooks.onWait/onResume
   let callers hide/show their loading UI around the dialog. */
export async function withPasswordRetry(fn, label, hooks = {}) {
  let lastAttempt = null;
  let prompts = 0;
  for (;;) {
    try {
      const result = await fn();
      if (lastAttempt) await rememberPassword(lastAttempt.password, lastAttempt.remember);
      return result;
    } catch (err) {
      const kind = ComicCore.passwordErrorKind(err);
      if (!kind) throw err;
      prompts += 1;
      if (prompts > 10) {
        toast(t('password.tooManyTries'));
        throw err; // never prompt forever
      }
      if (hooks.onWait) hooks.onWait();
      const answer = await promptPassword({
        wrong: kind === 'wrong' || !!lastAttempt,
        label,
      });
      if (hooks.onResume) hooks.onResume();
      if (!answer) throw new PasswordCancelled();
      lastAttempt = answer;
      // If registering the password fails, retrying would just prompt
      // again forever: surface the real error instead.
      await window.viewer.submitPassword(answer.password);
    }
  }
}
