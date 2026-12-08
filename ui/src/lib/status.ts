export type AppStatus = {
  liveTrading: boolean;
  engine: string;
  product: string;
};

const WEB_PREVIEW: AppStatus = {
  liveTrading: false,
  engine: "web preview",
  product: "Desk Terminal",
};

export async function readAppStatus(): Promise<AppStatus> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<AppStatus>("app_status");
  } catch {
    return WEB_PREVIEW;
  }
}
