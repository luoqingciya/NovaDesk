export function isValidDeviceId(id: string): boolean {
  return /^[A-Za-z0-9_-]{4,64}$/.test(id);
}

export function normalizeTestSignalUrl(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed || /\s/.test(trimmed)) {
    throw new Error("Signaling URL must not be empty or contain whitespace");
  }
  let scheme: "ws" | "wss";
  let rest: string;
  if (trimmed.startsWith("wss://")) {
    scheme = "wss";
    rest = trimmed.slice(6);
  } else if (trimmed.startsWith("ws://")) {
    scheme = "ws";
    rest = trimmed.slice(5);
  } else if (trimmed.startsWith("https://")) {
    scheme = "wss";
    rest = trimmed.slice(8);
  } else if (trimmed.startsWith("http://")) {
    scheme = "ws";
    rest = trimmed.slice(7);
  } else if (trimmed.includes("://")) {
    throw new Error("Unsupported URL scheme");
  } else {
    const slashIdx = trimmed.indexOf("/");
    const auth = slashIdx >= 0 ? trimmed.slice(0, slashIdx) : trimmed;
    const isIpOrLocal =
      auth === "localhost" ||
      auth.startsWith("localhost:") ||
      auth.startsWith("[") ||
      /^\d{1,3}(\.\d{1,3}){3}(:\d+)?$/.test(auth) ||
      (auth.includes(":") && !/\.\w+:\d+$/.test(auth));
    scheme = isIpOrLocal || auth.endsWith(":18081") ? "ws" : "wss";
    if (isIpOrLocal && !auth.includes(":") && !auth.startsWith("[")) {
      rest = `${auth}:18081${slashIdx >= 0 ? trimmed.slice(slashIdx) : "/ws/v1"}`;
    } else if (
      auth.includes(":") &&
      !auth.startsWith("[") &&
      /^[0-9a-fA-F:]+$/.test(auth) &&
      auth.split(":").length > 2
    ) {
      rest = `[${auth}]:18081${slashIdx >= 0 ? trimmed.slice(slashIdx) : "/ws/v1"}`;
    } else {
      rest = trimmed;
    }
  }
  const slashIdx = rest.indexOf("/");
  const authority = slashIdx >= 0 ? rest.slice(0, slashIdx) : rest;
  const path = slashIdx >= 0 ? rest.slice(slashIdx) : "";
  if (!authority) {
    throw new Error("Signaling server host must not be empty");
  }
  const normalizedPath = !path || path === "/" ? "/ws/v1" : path;
  return `${scheme}://${authority}${normalizedPath}`;
}

export function parseSharedCredentials(
  raw: string,
): { id: string; password: string } | null {
  const match = /^([A-Za-z0-9_ -]+)\s+\(([A-Za-z0-9]{6})\)$/.exec(raw.trim());
  if (!match) return null;
  const id = match[1].replace(/\s/g, "");
  if (!isValidDeviceId(id)) return null;
  return { id, password: match[2] };
}
