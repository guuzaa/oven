# Model connections

In desktop **Settings → Models & providers → Add provider**, or the first-run guide, filter by
**Coding plan** or **Pay-as-you-go API**. Check the selected URL and model, enter
the credential for this specific endpoint, and save. Repeat for the other account
to make both available in the composer’s model picker. Settings keeps both
connections visible even when a server cannot list models. Expand a connection
to edit its models, or use its gear to change the endpoint and credentials.
After the first setup, saving in Settings preserves the current model.
The TUI offers the same choices in
`/setup`. The CLI accepts the connection names below with `oven model add`.

Each new preset uses the OpenAI-compatible Chat Completions protocol. Oven appends
`/chat/completions` to the base URL. The local name before the slash in a model ID
selects the connection. Only the model part is sent to the provider. For example,
`zhipu-coding/glm-5.4` and `zhipu/glm-5.4` use separate saved provider tables.
An existing custom URL takes precedence. For a gateway, check its own model IDs
and billing terms. The filters do not look up a subscription or a balance.

## Connection reference

| Connection | Access | Base URL | Suggested model | Official documentation |
| --- | --- | --- | --- | --- |
| `zhipu-coding` | GLM Coding Plan | `https://open.bigmodel.cn/api/coding/paas/v4` | `glm-5.4` | [Setup](https://docs.bigmodel.cn/cn/coding-plan/tool/others) · [Model](https://docs.bigmodel.cn/cn/coding-plan/latest-model) |
| `zhipu` | Metered API | `https://open.bigmodel.cn/api/paas/v4` | `glm-5.3` | [GLM endpoints](https://docs.bigmodel.cn/cn/coding-plan/tool/others) · [Model](https://docs.bigmodel.cn/cn/guide/models/text/glm-5.3) |
| `zai-coding` | GLM Coding Plan | `https://api.z.ai/api/coding/paas/v4` | `glm-5.4` | [Setup](https://docs.z.ai/scenario-example/develop-tools/n8n) · [Model](https://docs.z.ai/guides/llm/glm-5.4) |
| `zai` | Metered API | `https://api.z.ai/api/paas/v4` | `glm-5.4` | [Setup](https://docs.z.ai/scenario-example/develop-tools/n8n) · [Model](https://docs.z.ai/guides/llm/glm-5.4) |
| `bailian-coding` | Coding Plan | `https://coding.dashscope.aliyuncs.com/v1` | `qwen3.7-plus` | [Setup](https://help.aliyun.com/zh/model-studio/more-tools) · [Model](https://help.aliyun.com/en/model-studio/coding-plan) |
| `bailian-token` | Token Plan | `https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1` | `qwen3.8-flash` | [Token Plan](https://help.aliyun.com/zh/model-studio/token-plan-personal-overview) |
| `bailian` | Metered API | `https://dashscope.aliyuncs.com/compatible-mode/v1` | `qwen3.8-flash` | [Endpoint](https://help.aliyun.com/zh/model-studio/base-url) · [Models](https://help.aliyun.com/zh/model-studio/models) |
| `volcengine-coding` | Coding Plan | `https://ark.cn-beijing.volces.com/api/coding/v3` | `ark-code-latest` | [Ark Coding Plan](https://console.volcengine.com/ark/region%3Acn-beijing/docs/coding-plan-personal-ai-pi) |
| `volcengine` | Metered API | `https://ark.cn-beijing.volces.com/api/v3` | `doubao-seed-2-2-turbo-261215` | [Ark API and example](https://docs.volcengine.com/docs/ark/streaming-output?lang=zh) |
| `deepseek` | Metered API | `https://api.deepseek.com` | `deepseek-flash` | [API](https://api-docs.deepseek.com/) · [Models and pricing](https://api-docs.deepseek.com/quick_start/pricing/) |

The model names are editable suggestions. Plans can restrict the region, eligible
tools, request volume and available models. Verify eligibility with the provider
before connecting. A metered endpoint can charge separately even when the same
vendor provides a subscription. Oven does not automatically retry a plan request
against a metered preset. If you manually add alternate endpoints, check those
addresses and their billing rules as well.

Some endpoints accept both types of key. For example, the default MiniMax URL
accepts a standard API key or an M Plan subscription key. Oven leaves that
entry unclassified. [MiniMax authentication and endpoints](https://platform.minimax.io/docs/guides/text-generation)

## Setup and costs

```sh
oven model add zhipu-coding --model glm-5.4
oven model add zhipu --model glm-5.4
oven model ls
```

Enter keys at the hidden prompt. The eight new presets require their own key
or an explicit `--api-key-env` in the CLI. Changing the URL prompts for a new
credential. Supplying `--model` skips CLI model discovery.
By default the CLI also makes a one-token verification request, which can count
toward usage. Pass `--no-verify` to skip it. The desktop and TUI may query the
configured endpoint for its model list as part of connection setup. Listing
the built-in suggestions requires no API key. See [Session titles](session-titles.md)
before selecting a separate model for automatic titles.

## Design

One provider entry with a billing switch is compact, but changing the endpoint can
accidentally reuse credentials or replace the previous connection. Separate saved
entries let both accounts coexist. A small offline list of presets adds a few static
strings to the binary and a handful of rows when opening setup. It needs no extra
requests, SDK, startup cache or background worker. Existing custom gateways keep
their saved settings. Billing labels describe the preset. Only the provider can
confirm the actual subscription and remaining quota.

The offline regression suite routes all eight new connections through a local
HTTP server. It checks the exact request paths, authorization headers, model
IDs and request counts. The desktop tests exercise the billing filters in all
four languages at the minimum and default window sizes in both themes.
