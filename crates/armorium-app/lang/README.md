# Translations of the Armorium window

Every text in the window goes through `tr("...")` (`armorium_ui::Catalog`
in the app's code). The English text is the key (no translation context).
Translations are compiled into the app from
`<code>/LC_MESSAGES/armorium-app.po` (gettext format), so nothing has to be
installed next to the exe.

Languages now: English (built in), Ukrainian (`uk`), German (`de`).

## Add a language

1. Copy `de/LC_MESSAGES/armorium-app.po` to `<code>/LC_MESSAGES/armorium-app.po`
   (`<code>` is the ISO 639-1 code, e.g. `pl`) and fix `Language:` and
   `Plural-Forms:` in the header.
2. Translate every `msgstr`. Keep `{}` placeholders as they are.
3. Add the language to `Language` in `src/settings.rs`, to `catalog()` in
   `src/main.rs` (the `include_str!` of the new file) and to the list in
   Settings > Language in `src/settings_page.rs` (written in its own
   language).

New or changed texts need new entries in every `.po` file:
`grep -rhoE 'tr\("[^"]*"\)' src` lists the texts in the code.

Untranslated texts show in English.
