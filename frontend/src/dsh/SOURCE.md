# DeepSeek Harness browser sources

These files were copied from DeepSeek Harness commit `46a7f68` under the MIT
license in `LICENSE`:

- Other directories retain the source mapping documented in the root README.

The `dsh/` copy is now purely presentational: `chat/`, `conversation/`,
`settings/`, `sidebar/`, `store/`, `theme/`, `tool/`, `ui-primitives/`, and
`workspace-path/` keep the styling and leaf components this page reuses. The
slot engine, its renderer, and the runtime it was assembled with are gone — page
composition is plain React, and the plugin page seat is
`frontend/src/plugins/` (`PluginPagesStore` + `PluginPageManager`) driven by
`frontend/src/host/runtime.tsx`.
