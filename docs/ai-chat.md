# AI chat in the Web UI

The pipeline page of `hoppin serve` has an **AI chat** button. The assistant explains the open pipeline or workflow and proposes changes to it, using Claude (Anthropic) or OpenAI.

## Setup

1. Open **Settings** (the gear in the header).
2. Enter an API key for Claude, OpenAI or both, and press **Save**. **Test** lists the models the key can use.
3. On the pipeline page, open **AI chat** and choose the service and model.

The services bill the account the key belongs to. Some models have their own conditions; Claude Opus 5.6, for example, needs 30-day data retention on the Anthropic side.

Keys are kept in the operating system's credential store (Keychain, Credential Manager, Secret Service) and are not shown again. Without a store, or with `--no-keychain`, a key lasts until `hoppin serve` stops. `ANTHROPIC_API_KEY` and `OPENAI_API_KEY` are used when no key was saved. `ANTHROPIC_BASE_URL` and `OPENAI_BASE_URL` point to another address, such as a gateway. `hoppin serve --no-ai` turns the chat off.

## Changes

The assistant cannot run, save or connect to anything. A change appears as a diff. It takes effect only when you press **Apply**, and **Undo** brings back the previous definition. If the definition changed after you asked, the proposal cannot be applied; ask again.

A proposal that changes addresses, `${…}` references, SQL or commands is marked. Check those before applying and running: a definition you opened from elsewhere can contain text written to steer an assistant.

## What is sent

Sent to the service you chose: your messages, the definition of the open pipeline or workflow, the selected step's name, and Hoppin's error messages about the definition. The assistant can also read Hoppin's guides.

Not sent: data rows, file contents, saved connection passwords.

Before sending, Hoppin replaces secrets written into the definition with placeholders: values of password, token, key and webhook settings, passwords and secret query values in URLs, and `Authorization` values. A secret written inside free text, such as SQL, cannot be recognized. A change that would move a placeholder is refused.

The conversation is kept only while the page is open.
