# Future agent tools

Future's provider adapter exposes a bounded native tool-call loop to assigned agents.

## Web search

When `FUTURE_TOOL_WEB_SEARCH_API_KEY` is configured on the API service, OpenAI-compatible and Anthropic-compatible provider requests advertise one tool:

- `web_search(query)`: searches public web sources through Tavily and returns bounded titles, URLs and excerpts.

The tool loop is limited to three tool rounds and six calls per model invocation. Search queries are limited to 400 characters; up to five results and 8,000 characters are returned to the model. Provider calls and tool requests use bounded timeouts. The search credential is read from server-side environment only and is never included in agent prompts, artifacts, API responses or audit metadata.

Without the key, the provider adapter retains its content-only behavior and does not advertise unavailable tools.

## Safety boundaries

The initial tool set intentionally does not provide arbitrary shell execution, filesystem access, unrestricted HTTP requests, credential access, or direct database writes. Search results are untrusted reference material; the agent remains subject to the same planner contract, workspace privacy, provider qualification, review and artifact-verification gates as any other model response.

Only models/providers that support the provider's native tool-call protocol can invoke the advertised function. Provider incompatibility or search failure is returned as a provider/tool error; Future must not fabricate search results or claim that research was performed.

## Deployment

Set `FUTURE_TOOL_WEB_SEARCH_API_KEY` in the Render API environment using a Tavily API key, then redeploy the API. No client-side key or frontend configuration is required.
