import type { IncomingMessage, ServerResponse } from "node:http";

import { onRequest as authenticate } from "../functions/_middleware.js";
import * as analyticsComparePeriods from "../functions/api/analytics-compare-periods.js";
import * as analyticsTrends from "../functions/api/analytics-trends.js";
import * as authCallback from "../functions/api/auth/callback.js";
import * as authLogin from "../functions/api/auth/login.js";
import * as authMe from "../functions/api/auth/me.js";
import * as authResetPassword from "../functions/api/auth/reset-password.js";
import * as blocks from "../functions/api/blocks.js";
import * as config from "../functions/api/config.js";
import * as cronCheckNotifications from "../functions/api/cron-check-notifications.js";
import * as dailyUsage from "../functions/api/daily-usage.js";
import * as deleteMachine from "../functions/api/delete-machine.js";
import * as exportDaily from "../functions/api/export-daily.js";
import * as exportSessions from "../functions/api/export-sessions.js";
import * as generateAgentConfig from "../functions/api/generate-agent-config.js";
import * as machineSummary from "../functions/api/machine-summary.js";
import * as machines from "../functions/api/machines.js";
import * as preferences from "../functions/api/preferences.js";
import * as projectCosts from "../functions/api/project-costs.js";
import * as rateLimits from "../functions/api/rate-limits.js";
import * as sessions from "../functions/api/sessions.js";
import * as statsExtra from "../functions/api/stats-extra.js";
import * as usageSummary from "../functions/api/usage-summary.js";
import * as weeklyEstimate from "../functions/api/weekly-estimate.js";

type CloudflareHandler = (context: {
  request: Request;
  env: NodeJS.ProcessEnv;
  params: Record<string, string>;
  data: Record<string, unknown>;
  next: () => Promise<Response>;
}) => Response | Promise<Response>;

type RouteModule = Record<string, unknown>;

const routes: Record<string, RouteModule> = {
  "analytics/compare-periods": analyticsComparePeriods,
  "analytics/trends": analyticsTrends,
  "auth/callback": authCallback,
  "auth/login": authLogin,
  "auth/me": authMe,
  "auth/reset-password": authResetPassword,
  blocks,
  config,
  "cron-check-notifications": cronCheckNotifications,
  "daily-usage": dailyUsage,
  "delete-machine": deleteMachine,
  "export-daily": exportDaily,
  "export-sessions": exportSessions,
  "generate-agent-config": generateAgentConfig,
  "machine-summary": machineSummary,
  machines,
  preferences,
  "project-costs": projectCosts,
  "rate-limits": rateLimits,
  sessions,
  "stats-extra": statsExtra,
  "usage-summary": usageSummary,
  "weekly-estimate": weeklyEstimate,
};

function handlerName(method: string): string {
  return `onRequest${method[0]}${method.slice(1).toLowerCase()}`;
}

function cronRequest(request: Request, route: string): Request {
  if (route !== "cron-check-notifications" || request.method !== "GET") {
    return request;
  }

  const secret = process.env.CRON_SECRET;
  if (!secret || request.headers.get("Authorization") !== `Bearer ${secret}`) {
    return request;
  }

  const headers = new Headers(request.headers);
  headers.set("X-Cron-Secret", secret);
  return new Request(request.url, { method: "POST", headers });
}

async function dispatch(incomingRequest: Request): Promise<Response> {
  const url = new URL(incomingRequest.url);
  const route = url.pathname.replace(/^\/api\/?/, "").replace(/\/$/, "");
  const request = cronRequest(incomingRequest, route);
  const routeModule = routes[route];
  const routeHandler = routeModule?.[handlerName(request.method)] as
    | CloudflareHandler
    | undefined;

  if (!routeModule) {
    return Response.json({ error: "Not found" }, { status: 404 });
  }

  if (!routeHandler) {
    return Response.json(
      { error: "Method not allowed" },
      {
        status: 405,
        headers: {
          Allow: Object.keys(routeModule)
            .filter((name) => name.startsWith("onRequest"))
            .map((name) => name.replace("onRequest", "").toUpperCase())
            .join(", "),
        },
      },
    );
  }

  const context = {
    request,
    env: process.env,
    params: { path: route },
    data: {},
    next: async () => routeHandler(context),
  };

  return (authenticate as unknown as CloudflareHandler)(context);
}

interface VercelRequest extends IncomingMessage {
  body?: unknown;
}

function webRequest(request: VercelRequest): Request {
  const protocolHeader = request.headers["x-forwarded-proto"];
  const protocol = Array.isArray(protocolHeader)
    ? protocolHeader[0]
    : protocolHeader || "https";
  const host = request.headers.host || "localhost";
  const url = `${protocol}://${host}${request.url || "/"}`;
  const headers = new Headers();

  for (const [name, value] of Object.entries(request.headers)) {
    if (Array.isArray(value)) {
      value.forEach((item) => headers.append(name, item));
    } else if (value !== undefined) {
      headers.set(name, value);
    }
  }

  const method = request.method || "GET";
  let body: BodyInit | undefined;

  if (method !== "GET" && method !== "HEAD" && request.body !== undefined) {
    body =
      typeof request.body === "string"
        ? request.body
        : JSON.stringify(request.body);
  }

  return new Request(url, { method, headers, body });
}

export default async function handler(
  request: VercelRequest,
  response: ServerResponse,
): Promise<void> {
  const result = await dispatch(webRequest(request));
  response.statusCode = result.status;
  result.headers.forEach((value, name) => response.setHeader(name, value));
  response.end(Buffer.from(await result.arrayBuffer()));
}
