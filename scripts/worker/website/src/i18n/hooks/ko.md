<h2 id="hook-timing">훅 실행 시점</h2>

명령을 실행하기 직전에 막거나 답변을 보내기 전에 한 번 더 검토하려면 훅을 사용합니다. 아래 예시에서 주 에이전트가 한 턴 동안 어떤 순서로 훅을 호출하는지 확인해 보세요.

바로 가기 [session_start](#1-session_start) · [before_turn](#2-before_turn) · [before_step](#3-before_step) · [build_context](#4-build_context) · [before_tool_call](#5-before_tool_call) · [after_tool_call](#6-after_tool_call) · [after_step](#7-after_step) · [before_finish](#8-before_finish).

<h3 id="follow-one-turn">턴 추적</h3>

<div id="hook-walkthrough">

1. **턴 시작**
   - [`session_start`](#1-session_start) · 인스턴스마다
   - 입력을 기록에 저장
   - [`before_turn`](#2-before_turn) · 턴마다 한 번

2. **1단계 · 도구 실행**
   - [`before_step`](#3-before_step) · `ctx.index = 1`
   - [`build_context`](#4-build_context) → 모델
   - [`before_tool_call`](#5-before_tool_call) × 2
   - 병렬 실행

     <div class="hook-runs">
       <div><code>grep</code> <span>두 번째 완료</span></div>
       <div><code>file_read</code> <span>첫 번째 완료</span></div>
     </div>

   - 저장 순서: `grep` → `file_read`
   - [`after_tool_call`](#6-after_tool_call) × 2
   - [`after_step`](#7-after_step) · `ctx.final = false`

3. **2단계 · 초안 검토**
   - [`before_step`](#3-before_step) · `ctx.index = 2`
   - [`build_context`](#4-build_context) → 모델
   - [`after_step`](#7-after_step) · `ctx.final = true`
   - [`before_finish`](#8-before_finish) → **continue**
   - 초안을 유지하고 근거를 확인합니다.

4. **3단계 · 답변 수락**
   - [`before_step`](#3-before_step) · `ctx.index = 3`
   - [`build_context`](#4-build_context) → 모델
   - [`after_step`](#7-after_step) · `ctx.final = true`
   - [`before_finish`](#8-before_finish) → **accept**
   - 세션 저장

</div>

<h3 id="try-a-hook">훅 체험</h3>

예시를 `.oven/plugins/<plugin-id>.js`로 저장하고 `/plugins reload`를 실행한 뒤 검토하고 승인하세요. 각 훅은 한 번만 선언합니다. 턴 훅은 `ctx.turn.id`, `ctx.mode`과 플러그인 자체 `ctx.turn.state`를 공유합니다.

### 1. session_start

등록 확인 후 **새 인스턴스마다 한 번** 실행합니다. 대화를 지우면 새 인스턴스를 만들고 압축 시에는 유지합니다.

<pre data-example="session_start"></pre>

### 2. before_turn

**입력 기록 후** 첫 단계 전에 실행됩니다. 지침은 이번 턴의 모든 단계에 적용됩니다.

<pre data-example="before_turn"></pre>

### 3. before_step

**요청마다 실행 전** 호출됩니다. 첫 단계는 도구 두 개로 제한하고 이후에는 일반 권한을 사용합니다.

<pre data-example="before_step"></pre>

### 4. build_context

**모든 before_step 이후** 모델을 호출하기 전입니다. 두 훅 모두 `instruction`, `tools`, `prefer_tools`를 받습니다. 도구 목록은 교집합을 취하고 선호 설정은 권한을 부여하지 않습니다.

<pre data-example="build_context"></pre>

### 5. before_tool_call

**각 호출 분석 후** 권한 검사와 승인 전입니다. JavaScript 조건으로 이름과 인수를 대조합니다.

<pre data-example="before_tool_call"></pre>

- `bash`는 모든 인수에서 차단합니다.
- `file_write`에서 `path = "README.md"`이면 차단합니다.
- `file_write`에서 `path = "./README.md"`이거나 `file_edit`이면 일반 검사를 진행합니다. 문자열이 정확히 일치할 때만 적용됩니다.

`null` 또는 `{block = false}`을 반환하면 검사를 계속합니다. 모든 플러그인이 거부할 수 있습니다. 잘못된 JSON이나 알 수 없는 도구는 훅 전에 실패할 수 있습니다.

### 6. after_tool_call

**모든 결과 기록 후** 요청 순서로 호출마다 한 번 실행합니다. 결과는 `success`, `failed`, `rejected`, `cancelled`입니다.

<pre data-example="after_tool_call"></pre>

### 7. after_step

**도구 결과 관찰 후** 단계 종료 전입니다. 도구 호출이 없는 응답은 `ctx.final = true`이며 검토를 기다립니다.

<pre data-example="after_step"></pre>

### 8. before_finish

**after_step 이후** 초안마다 한 번 실행합니다. 한 번 더 확인한 뒤 다음 초안을 수락합니다.

<pre data-example="before_finish"></pre>

- `null`로 **수락**합니다.
- **계속**하려면 다음 요청에 비어 있지 않은 지침을 줍니다. 여러 요청은 턴 예산 내에서 한 단계로 합칩니다.
- `{action = "abort", reason = "Missing evidence"}`로 **중단**합니다. 계속보다 우선하며 초안을 폐기합니다.

<details>
<summary>콜백 순서, 상태 및 실패</summary>

- 활성 내장 명령부터 실행한 뒤 외부 플러그인을 ID 순으로 실행합니다. 일반 프롬프트에서도 훅이 실행됩니다.
- 컨텍스트는 복사본입니다. 턴 표시는 `ctx.turn.state`, 인스턴스 표시는 `ctx.session.state`에 저장합니다. `before_tool_call`에서 `ctx.index`가 필요하면 `before_step`에 저장합니다.
- 필요한 권한이 있는 `after_tool_call`, `after_step`, `before_finish`만 작업 공간 읽기를 요청할 수 있습니다. 읽기와 제어는 다른 플러그인으로 분리하세요. 위임된 읽기는 관찰 없이 제어를 실행할 수 있습니다.
- 콜백마다 2초입니다. `session_start` 오류는 활성화를 막고 요청 훅 오류는 턴을 중지합니다. `before_tool_call` 오류나 잘못된 결정은 호출을 거부합니다.
- 관찰 결과는 무시합니다. 관찰자, `before_turn` 및 외부 `before_finish` 오류는 기록합니다. 내장 명령 자체의 종료 오류는 워크플로를 중지합니다.
- 실패나 취소 시 남은 훅을 건너뛸 수 있습니다. 검토 중 취소하면 초안을 폐기합니다.

</details>
