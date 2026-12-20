import {
  App,
  applyDocumentTheme,
  applyHostStyleVariables,
  type McpUiDisplayMode,
  type McpUiHostContext,
} from "@modelcontextprotocol/ext-apps";

type Weather = {
  city: string;
  conditions: string;
  temperatureCelsius: number;
  updatedAt: string;
};

const app = new App(
  { name: "Product OS MCP Apps reference view", version: "1.0.0" },
  { availableDisplayModes: ["inline", "fullscreen"] },
);
const main = document.querySelector<HTMLElement>("#main")!;
const status = document.querySelector<HTMLElement>("#status")!;
const summary = document.querySelector<HTMLElement>("#summary")!;
const details = document.querySelector<HTMLElement>("#details")!;
const hostContext = document.querySelector<HTMLElement>("#host-context")!;
const inputState = document.querySelector<HTMLElement>("#input-state")!;
const cityInput = document.querySelector<HTMLInputElement>("#city")!;
const refreshButton = document.querySelector<HTMLButtonElement>("#refresh")!;
const refreshForm = document.querySelector<HTMLFormElement>("#refresh-form")!;
const hostActions = document.querySelector<HTMLDivElement>("#host-actions")!;
const shareButton = document.querySelector<HTMLButtonElement>("#share")!;
const messageButton = document.querySelector<HTMLButtonElement>("#message")!;
const openLinkButton = document.querySelector<HTMLButtonElement>("#open-link")!;
const downloadButton = document.querySelector<HTMLButtonElement>("#download")!;
const displayModeButton = document.querySelector<HTMLButtonElement>("#display-mode")!;

function updateWeather(value: unknown): void {
  if (!value || typeof value !== "object") return;
  const weather = value as Partial<Weather>;
  if (
    typeof weather.city !== "string" ||
    typeof weather.conditions !== "string" ||
    typeof weather.temperatureCelsius !== "number"
  ) return;

  cityInput.value = weather.city;
  summary.textContent = `${weather.conditions}, ${weather.temperatureCelsius} °C`;
  details.textContent = `Forecast for ${weather.city}. Updated ${weather.updatedAt ?? "just now"}.`;
  status.textContent = "Weather loaded.";
}

function applyHostContext(context: McpUiHostContext): void {
  if (context.theme) applyDocumentTheme(context.theme);
  if (context.styles?.variables) applyHostStyleVariables(context.styles.variables);
  if (context.safeAreaInsets) {
    main.style.paddingTop = `${context.safeAreaInsets.top}px`;
    main.style.paddingRight = `${context.safeAreaInsets.right}px`;
    main.style.paddingBottom = `${context.safeAreaInsets.bottom}px`;
    main.style.paddingLeft = `${context.safeAreaInsets.left}px`;
  }

  const labels = [context.theme, context.locale, context.timeZone].filter(Boolean);
  hostContext.textContent = labels.length ? `Host context: ${labels.join(" · ")}` : "Host context received.";
}

function syncHostFeatures(capabilities = app.getHostCapabilities()): void {
  refreshForm.hidden = !capabilities?.serverTools;
  shareButton.hidden = !capabilities?.updateModelContext;
  messageButton.hidden = !capabilities?.message;
  openLinkButton.hidden = !capabilities?.openLinks;
  downloadButton.hidden = !capabilities?.downloadFile;

  const context = app.getHostContext();
  const modes = context?.availableDisplayModes ?? [];
  const canToggleDisplayMode = modes.includes("inline") && modes.includes("fullscreen");
  displayModeButton.hidden = !capabilities || !canToggleDisplayMode;
  displayModeButton.textContent = context?.displayMode === "fullscreen" ? "Return to inline" : "Expand view";
  hostActions.hidden = [shareButton, messageButton, openLinkButton, downloadButton, displayModeButton]
    .every((button) => button.hidden);
}

function currentForecastSummary(): string {
  return `${summary.textContent ?? ""} ${details.textContent ?? ""}`.trim();
}

// Register lifecycle and data handlers before connect so the initial result is not lost.
app.ontoolinput = ({ arguments: args }) => {
  inputState.textContent = JSON.stringify(args ?? {}, null, 2);
  inputState.hidden = false;
  if (typeof args?.city === "string") cityInput.value = args.city;
};

app.ontoolinputpartial = ({ arguments: args }) => {
  if (typeof args?.city === "string") cityInput.value = args.city;
};

app.ontoolresult = (result) => {
  updateWeather(result.structuredContent);
  if (!result.structuredContent) {
    const text = result.content?.find((block) => block.type === "text");
    if (text?.type === "text") summary.textContent = text.text;
  }
};

app.onhostcontextchanged = (context) => {
  applyHostContext(context);
  syncHostFeatures();
};
app.onerror = (error) => {
  console.error("MCP Apps host communication failed", error);
  status.textContent = "The host connection reported an error.";
};
app.onteardown = async () => {
  status.textContent = "The host is closing this view.";
  return {};
};

refreshForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  refreshButton.disabled = true;
  status.textContent = "Refreshing…";
  try {
    const result = await app.callServerTool({
      name: "refresh_weather",
      arguments: { city: cityInput.value.trim() || "Reykjavik" },
    });
    updateWeather(result.structuredContent);
    if (result.isError) status.textContent = "The server could not refresh the forecast.";
  } catch (error) {
    console.error("Weather tool call failed", error);
    status.textContent = "The host could not call the weather tool.";
  } finally {
    refreshButton.disabled = false;
  }
});

shareButton.addEventListener("click", async () => {
  try {
    await app.updateModelContext({
      content: [{ type: "text", text: `Weather currently selected in the view: ${currentForecastSummary()}` }],
      structuredContent: { city: cityInput.value, summary: summary.textContent },
    });
    status.textContent = "The current selection was shared with the model context.";
  } catch (error) {
    console.error("Model context update failed", error);
    status.textContent = "The host did not accept the model context update.";
  }
});

messageButton.addEventListener("click", async () => {
  try {
    const result = await app.sendMessage({
      role: "user",
      content: [{ type: "text", text: `Please help me with this forecast: ${currentForecastSummary()}` }],
    });
    status.textContent = result.isError
      ? "The host did not accept the chat message."
      : "The forecast was sent to chat.";
  } catch (error) {
    console.error("Chat message request failed", error);
    status.textContent = "The host could not send a chat message.";
  }
});

openLinkButton.addEventListener("click", async () => {
  const url = "https://modelcontextprotocol.io/";
  try {
    const result = await app.openLink({ url });
    status.textContent = result.isError
      ? "The host denied the link request."
      : "The host opened MCP documentation.";
  } catch (error) {
    console.error("External link request failed", error);
    status.textContent = "The host could not open the link.";
  }
});

downloadButton.addEventListener("click", async () => {
  const forecast = {
    city: cityInput.value.trim(),
    summary: summary.textContent,
    details: details.textContent,
    exportedAt: new Date().toISOString(),
  };
  try {
    const result = await app.downloadFile({
      contents: [{
        type: "resource",
        resource: {
          uri: "file:///weather-summary.json",
          mimeType: "application/json",
          text: JSON.stringify(forecast, null, 2),
        },
      }],
    });
    status.textContent = result.isError
      ? "The host denied or cancelled the download."
      : "The host accepted the forecast download.";
  } catch (error) {
    console.error("Download request failed", error);
    status.textContent = "The host could not download the forecast.";
  }
});

displayModeButton.addEventListener("click", async () => {
  const context = app.getHostContext();
  const availableModes = context?.availableDisplayModes ?? [];
  const nextMode: McpUiDisplayMode = context?.displayMode === "fullscreen" ? "inline" : "fullscreen";
  if (!availableModes.includes(nextMode)) {
    status.textContent = `The host does not offer ${nextMode} mode.`;
    return;
  }

  try {
    const result = await app.requestDisplayMode({ mode: nextMode });
    displayModeButton.textContent = result.mode === "fullscreen" ? "Return to inline" : "Expand view";
    status.textContent = result.mode === nextMode
      ? `The host changed the view to ${result.mode} mode.`
      : `The host kept the view in ${result.mode} mode.`;
  } catch (error) {
    console.error("Display mode request failed", error);
    status.textContent = "The host could not change the display mode.";
  }
});

app.connect().then(() => {
  const initialContext = app.getHostContext();
  if (initialContext) applyHostContext(initialContext);
  syncHostFeatures();
  status.textContent = "Connected to the MCP Apps host.";
}).catch((error: unknown) => {
  console.error("Could not connect to the MCP Apps host", error);
  status.textContent = "Waiting for a compatible MCP Apps host.";
});
