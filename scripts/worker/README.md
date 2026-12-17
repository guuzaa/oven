# Distribution mirror

A Cloudflare Worker that serves oven's downloads and public site from one CDN
hostname instead of `github.com` / `raw.githubusercontent.com` /
`api.github.com`. GitHub stays the only source of truth; nothing is uploaded or
kept in sync here.

| Path | Upstream | Edge TTL |
| --- | --- | --- |
| `/dl/<tag>/<asset>` | `github.com/guuzaa/oven/releases/download/<tag>/<asset>` | 1 year (tagged paths are immutable) |
| `/tags/<tag>` | `api.github.com/repos/guuzaa/oven/releases/tags/<tag>` | 60 s |
| `/install`, `/install.sh`, `/install.ps1` | `raw.githubusercontent.com/guuzaa/oven/<branch>/scripts/` | 60 s |
| `/latest` | `api.github.com/repos/guuzaa/oven/releases/latest` | 60 s |
| `/changelog` | `raw.githubusercontent.com/guuzaa/oven/<branch>/CHANGELOG.md` | 60 s |
| `/_health` | — | no-store |
| website routes | `website/dist/` (see [Site](#site)) | static assets |

## Site

The website uses Astro, strict TypeScript and Tailwind CSS. From `scripts/worker/website`,
use Node 24 and the pnpm version pinned in `package.json`.

```sh
pnpm install --frozen-lockfile
pnpm check
pnpm test
pnpm build
```

Run `pnpm dev` for the static site. For distribution endpoints and live release
data, build first and run `pnpm dlx wrangler dev` from `scripts/worker`.
Astro dev and preview proxy `/latest` and `/dl/` to the public mirror. The downloads
page links to GitHub Releases if release data is unavailable.
Local installer snippets use the public hostname.

Astro generates separate HTML files for `/`, `/docs`, `/downloads`, `/releases`
and `/roadmap`. Workers Static Assets resolves extensionless URLs and handles
missing files. The Worker still serves all mirror endpoints.
The releases page compiles the repository's `CHANGELOG.md` at build time.
Update the curated roadmap in `website/src/pages/[...lang]/roadmap.astro` as milestones ship.
The desktop example uses illustrative data and never executes commands.
The interactive docs live in `website/src/pages/[...lang]/docs.astro` and `website/src/lib/docs.ts`.
The JavaScript guide in `website/src/components/PluginGuide.astro` imports the repository's
`examples/plugins/review.js` as text and shares JavaScript samples with [hook timing](../../docs/hooks.md). Run the [offline cases](../../docs/runtime.md#test-javascript-tools)
when changing the example.

Downloads read `/latest` at runtime. Update `website/src/lib/assets.ts` and its
tests when package names change. Keep the site URL in `website/astro.config.ts` and
`website/public/robots.txt` in sync with the zone. The build generates the sitemap.
Regenerate the social image from `scripts/worker` after editing `og.html`.

```sh
chrome --headless --window-size=1200,630 --screenshot=website/public/og.png og.html
```

### Website languages

English keeps the original URLs. Simplified Chinese, Japanese and Korean use
`/zh`, `/ja` and `/ko`. The language picker keeps the current page and fragment.
Use `localPath` for page links. Leave Worker endpoints and static assets at the root.

To add Spanish, for example, work in `website/src/i18n/`.

1. Translate `en.ts` into `es.ts`. Preserve typesafe-i18n arguments such as
   `{n:number}` and link destinations. Use `{{n:archivo|archivos}}` for plurals.
2. Import the catalog in `index.ts` and add
   `{ prefix: "es", lang: "es", name: "Español", messages: es }` to `locales`.
   Routes, language links and sitemap entries use this list.
3. Translate a sibling hook guide into `hooks/es.md`. Keep the heading IDs and
   example placeholders. Add section summaries to `releases/es.json`, keyed by
   version tag and original heading. Missing guides and release sections display
   the English source. The full changelog stays available in every language.

## Distribution

`/install` is the single entrypoint: it serves `install.ps1` to a `User-Agent`
carrying `PowerShell/` (which is what `irm` sends) and `install.sh` to anything
else. Both variants are stored under the canonical `/install.sh` and
`/install.ps1` keys and the response carries `Vary: User-Agent`, so no cache can
hand the shell script to a Windows client, and purging the two canonical paths
also drops `/install`.

GitHub answers an asset URL with a 302 to a signed `release-assets` URL that
expires in minutes. The worker follows that redirect and stores only the final
200 body, keyed by the public URL (`https://<hostname>/dl/...`). A zone purge of
that URL drops the copy. Redirects and non-200 responses are not stored.
Redirect targets are limited to GitHub hostnames.

The worker is not an open proxy: the upstream repository is baked into the
source, and a path matching none of the regexes above never reaches an upstream
at all — it is answered by the site. Republishing the same tag does not refresh
an asset already cached for a year; purge that exact `/dl/...` URL if you
replace one.

Both installers verify each download against the digest GitHub records for that
asset in the release JSON (`/latest` or `/tags/<tag>`), so there is nothing to
compute or publish here. Because that JSON is cached for 60 s while the binary is
cached for a year, a re-published tag stops being installable rather than
silently reinstalling the cached binary — purge the `/dl/<tag>/<asset>` URL to
recover.

## Setup

1. Put your hostname in `wrangler.toml`'s `routes`. The zone must already be
   hosted on Cloudflare for `custom_domain` to be created. `website/astro.config.ts`
   ships with `https://oven.paulden.site` as the fallback mirror, so update it
   when renaming the zone.
2. `pnpm dlx wrangler login`
3. `pnpm dlx wrangler secret put GITHUB_TOKEN` — optional but recommended: a
   fine-grained PAT with public-repository read access lifts `/latest` and
   `/tags/<tag>` from 60 to 5000 requests per hour. With the 60 s cache they are
   hit a few times an hour.
4. Build the [site](#site), then run `pnpm dlx wrangler deploy`
5. `DEFAULT_MIRROR` in `scripts/install.sh` and `scripts/install.ps1` already
   points at the zone. Setting `OVEN_MIRROR` (or `$env:OVEN_MIRROR`) to an empty
   string makes an install skip the mirror and go straight to GitHub.

Releases do not purge anything. `/latest` and the installers can lag up to their
60 s TTL after a release, so an install in that window gets the previous version
and a later run gets the new one; the digests always match the tag they resolve.

## Checking

```console
$ curl -fsSL -D - -o /dev/null https://<hostname>/latest | grep -i x-oven-cache
$ curl -fsSL -D - -o /dev/null https://<hostname>/dl/v0.0.9/oven-v0.0.9-x86_64-unknown-linux-musl.tar.gz | grep -iE 'x-oven-cache|content-length'
$ curl -fsSL https://<hostname>/tags/v0.0.9 | head -c 120
$ curl -fsSL https://<hostname>/downloads | grep -c 'id="packages"'
$ curl -fsSL -o /dev/null -w '%{http_code}\n' https://<hostname>/icon.svg
$ curl -fsSL https://<hostname>/robots.txt | tail -1
$ curl -fsSL https://<hostname>/sitemap.xml | grep -c '<loc>'
$ curl -fsSL -o /dev/null -w '%{content_type} %{size_download}\n' https://<hostname>/og.png
```

The first asset request is `x-oven-cache: MISS`, the second is `HIT`, and
`content-length` matches the GitHub release asset.
