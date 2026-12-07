# Translations of the Armorium window

Every text in the window (`ui/*.slint`, `ui/tabs/*.slint`) is wrapped in `@tr("...")`. The English text is
the key (no translation context). Translations are compiled into the app
from `<code>/LC_MESSAGES/armorium-gui.po` (gettext format), so nothing has
to be installed next to the exe.

Languages now: English (built in), Ukrainian (`uk`), German (`de`).

## Add a language

1. Copy `de/LC_MESSAGES/armorium-gui.po` to `<code>/LC_MESSAGES/armorium-gui.po`
   (`<code>` is the ISO 639-1 code, e.g. `pl`) and fix `Language:` and
   `Plural-Forms:` in the header.
2. Translate every `msgstr`. Keep `{}` placeholders as they are.
3. Add the language to `Language` in `src/settings.rs` and to the list in
   Settings > Language in `ui/tabs/settings.slint` (written in its own language).

New or changed texts need new entries in every `.po` file;
`slint-tr-extractor ui/*.slint ui/tabs/*.slint --no-default-translation-context`
lists them.

Untranslated texts show in English.
