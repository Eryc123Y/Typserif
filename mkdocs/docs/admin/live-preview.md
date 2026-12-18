# Live preview

**Site Settings → Content → Live Preview** limits how many [live previews](../guide/preview-and-export.md) can be open at once and how quickly they update. Every open document or project keeps one WebSocket connection to the server, which sends new pages while people type.

| Setting | Default | What it does |
|---|---|---|
| Previews for each person | `40` | How many previews one account can have open at the same time. 1 to 1000. |
| Previews for each address when signed out | `200` | The same limit for visitors who opened a share link. Everyone on the same network counts together. 1 to 10000. |
| Compile delay (ms) | `0` | How long a Typst preview waits after a change before compiling. Changes made while it waits are compiled together. 0 to 2000. |

On a small server, such as a Raspberry Pi or Orange Pi, a delay of 200 to 500 ms saves a lot of processor time while people type. The preview, and [typing in the preview](../guide/preview-and-export.md), then lag behind by that much. LaTeX previews always wait 1.5 seconds.

When several people have the same document open with the same access, the server compiles each change once and sends the result to all of them.

Over the limit, a newly opened document shows no live pages until another one closes. It keeps trying by itself.

The defaults come from the `PREVIEW_MAX_CONNECTIONS_PER_USER`, `PREVIEW_MAX_CONNECTIONS_PER_ADDRESS` and `PREVIEW_COMPILE_DELAY_MS` [environment variables](../self-hosting/configuration.md#typst-compiles) until you save values here. Changes apply to previews opened afterwards. With [several copies](../self-hosting/scaling.md) of Typserif, each copy counts its own connections. Every change is recorded in the [audit log](security.md).

Behind a reverse proxy, set `TRUST_PROXY_HEADERS=true`. Without it, all signed-out visitors seem to come from the proxy's address and share one limit. See [HTTPS and reverse proxies](../self-hosting/reverse-proxy.md).
