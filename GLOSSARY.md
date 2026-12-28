# copilot-powerline

A status line for GitHub Copilot CLI that keeps context usage, spend, prompt-cache health and session activity visible while you work.

## Sessions and activity

**Session**:
One Copilot CLI conversation, identified by its session id.
_Avoid_: Chat, conversation

**Turn**:
One user prompt and everything Copilot does in response to it. A Turn contains one or more Steps.
_Avoid_: Request, exchange

**Step**:
A single model call within a Session, sub-agent calls included; the smallest unit of activity the status line can tell apart.
_Avoid_: Call, turn, request

**Refresh**:
One run of the status line, triggered by Copilot CLI on an event or on its refresh timer. A Refresh shows a new Step only if the Session's counters moved since the previous one.
_Avoid_: Tick, update, render

**Idle Time**:
How long the Session has gone without a Step. Typing, reading and long tool runs all count as idle.
_Avoid_: Inactivity, break time

**Step Gap**:
The time from the start of one Step to the start of the next Step of the same agent on the same model. Unlike **Idle Time**, it looks back at two past Steps rather than at the live Session.
_Avoid_: Idle gap, gap

## Context and tokens

**Context Window**:
The tokens the model currently holds for the Session, measured against the model's context limit. For Fusion, the displayed limit is conservative across its model pool, not a context limit belonging to the orchestrator.
_Avoid_: Tokens (as the name of this concept), prompt size

**Total Session Tokens**:
All tokens exchanged in the Session (input, output and cached) across every Turn and compaction. Unlike the Context Window, it only grows.
_Avoid_: Total tokens, throughput

**Reasoning Tokens**:
Tokens a model spends thinking before it answers, accumulated over the Session.
_Avoid_: Think tokens, thinking budget

## Event data

**Event Log**:
Copilot's own record of what happened in a Session, one entry per event. It carries what the status line payload does not, such as per-Step usage and tool runs.
_Avoid_: Transcript, session file, history

**Usage Record**:
The Event Log's entry for one Step: its model, token counts and the size of the tool definitions at that moment.
_Avoid_: Step record, call record

**Tool Overhead**:
The tokens the tool definitions that Copilot sends in full add to every request. Tools loaded on demand do not count. It is read from the latest Step of the main agent, because sub-agents get their own tool set.
_Avoid_: Tool tokens, MCP cost, tool size

**Fusion Routing**:
Fusion's choice of an execution pattern and models for a Turn. An execution pattern can be single-model, cascade (solver, judge, conditional repair), or critique (draft, review, revision).

**Fusion Phase**:
A model's role within a Fusion Turn, such as drafting, judging, critiquing or repairing. A Phase can contain multiple Steps; a planned Phase need not run.

## Prompt cache

**Prompt Cache**:
Copilot's cache of recently sent context; tokens read from it cost less than tokens sent fresh.
_Avoid_: Cache (unqualified, when other caches are in play)

**Cache Hit Rate**:
The share of the Session's prompt tokens served from the Prompt Cache.
_Avoid_: Cache ratio, cache efficiency

**Cache Trend**:
Whether the latest Step hit the Prompt Cache clearly more or clearly less than the Session average before it.

**Cache Miss**:
A Step that sent a large number of input tokens not read from the Prompt Cache, such as the first Step after the cache expired.
_Avoid_: Cold start, cache flush

**Prefix Loss**:
A Step that read from the **Prompt Cache** less than half of the prompt that the same agent sent to the same model in its previous Step, so it paid again for context that should have been cached. Unlike a **Cache Miss**, it is measured against that previous prompt, not against a fixed number of tokens.
_Avoid_: Prefix miss, cache wipe, mid-session miss

**Model Family**:
A group of models whose **Prompt Cache** is expected to behave alike: Claude with 5-minute cache writes, Claude with 1-hour cache writes, OpenAI and Gemini. A Claude Step belongs to the 1-hour family when it wrote 1-hour cache tokens, so one model can fall in either family from one Step to the next.
_Avoid_: Provider family, vendor

**Cold Cache**:
A Prompt Cache that has expired, so the next Step re-reads the whole Context Window at full price. Known from the expiry time that Copilot reports with the latest main-agent Step (`cacheExpiresAt`), not from Idle Time.
_Avoid_: Expired cache, cache expiry

**Long-Break Reminder**:
The warning shown once the Prompt Cache of the latest main-agent Step has expired, saying how long the session has been idle and that the cache is cold.
_Avoid_: Cache expiry, TTL warning

**Flash**:
The short-lived notice of a recent large Cache Miss, with its price and likely cause, or of a compaction.
_Avoid_: Alert, notification, event feed

## Spend

**AI Credit**:
The unit Copilot bills model usage in. Its **List Price** is USD 0.01; what a user actually pays depends on their plan.
_Avoid_: AIC (in prose), AIU, credit

**Nano AIU**:
One billionth of an **AI Credit**, the unit Copilot reports usage in.

**List Price**:
What **AI Credits** are worth in US dollars, at USD 0.01 each. Spend is shown at this price, which need not be what the user pays.

**Session Spend**:
The AI Credits consumed by the current Session so far, shown in USD at **List Price**.
_Avoid_: Session cost, session usage

**Month Spend**:
A local estimate of this CLI's AI Credit spend in the current UTC calendar month: every other Session from the 1st of the month, plus the whole current Session even if it started earlier.
_Avoid_: Monthly cost, month-to-date usage

**Cycle**:
GitHub's billing period for AI Credits: the UTC calendar month, resetting at midnight UTC on the 1st.
_Avoid_: Billing month, period

**Cycle Spend**:
GitHub's own count of the AI Credits used in the current Cycle, across every Copilot surface (IDE, github.com, CLI), not just this CLI. It covers the same period as Month Spend but is recorded by GitHub, so it can briefly trail Month Spend after a Step; otherwise the two differ by the usage on other surfaces.
_Avoid_: Cycle cost, cycle usage, GitHub usage

**Decimal Places**:
How many decimals a spend amount is shown with, from 0 to 11. One **Nano AIU** is worth USD 0.00000000001, so a larger setting counts as 11.

**Spend Alert**:
The flag raised when Session, Month or Cycle Spend goes above a limit the user set.
_Avoid_: Budget warning, limit alert

**No-Cache Price**:
What a set of Steps would have cost if every prompt token had been paid at its Step's input rate, as if the **Prompt Cache** did not exist.
_Avoid_: 0%-cache counterfactual, uncached cost

**Prefix Loss Cost**:
What a **Prefix Loss** paid, above the cache-read rate, for the prefix it lost.
_Avoid_: Extra miss cost, miss tax

**Cache Cost Report**:
A look back over past Sessions that breaks their spend down by how they used the **Prompt Cache**, with its **No-Cache Price** and **Prefix Loss Cost**.
_Avoid_: Report (unqualified), audit, post-mortem

**Spend Spike**:
A Step that cost much more per token than the Session average, a hint of pricier model routing or a Cache Miss on a large context.
_Avoid_: Cost spike, expensive step

## Presentation

**Segment**:
One item of the status line, such as Context Window or Session Spend, that the user can enable, order and configure.
_Avoid_: Widget, field, module

**Display Mode**:
Which list of Segments the status line shows: Full Mode shows them all, Compact Mode a shorter list for normal work.
_Avoid_: View, layout

**Style**:
How Segments are framed and separated (minimal, powerline, capsule or plain).
_Avoid_: Layout, skin

**Theme**:
The colour palette applied to Segments.
_Avoid_: Colour scheme, skin

**Icon Set**:
How each Segment is labelled: Nerd Font glyphs, emoji, or plain text.
_Avoid_: Glyphs, symbols

**Bridge**:
The experimental way to run copilot-powerline in which claude-powerline draws the status line from Copilot's data. Its segments are claude-powerline's, not our **Segments**.
_Avoid_: Adapter, port, wrapper

**Usage Slot**:
The usage of every Session in one quarter of an hour, the unit in which the **Bridge** hands spend to claude-powerline.
_Avoid_: Bucket, time window

## Pull request

**Pull Request State**:
Whether a pull request is open, merged, or closed without being merged. Only an open pull request has a **Review State**; a draft that was closed is closed.
_Avoid_: PR status, merge status

**Review State**:
The verdict a pull request's reviews add up to: draft, approved or changes requested. A pull request with no deciding review has none.
_Avoid_: Review status, PR status

**Unresolved Thread**:
A review conversation on a pull request not yet marked resolved, including ones on code that has since changed.
_Avoid_: Open comment, pending review

**Branch Size**:
How much the current branch changed compared with the remote default branch: its Committed Part, followed by its Uncommitted Part. It warns that a pull request is growing too big to review.
_Avoid_: Diff size, PR size, branch changes

**Committed Part**:
The lines added and removed, and the files changed, by the branch's commits since its merge base with the remote default branch. It matches what the pull request shows.
_Avoid_: Branch diff

**Uncommitted Part**:
The lines added and removed in tracked files, staged or not, that are not committed yet. Untracked files do not count.
_Avoid_: Working changes, pending changes
