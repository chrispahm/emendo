import { appendFileSync, mkdirSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { defineConfig } from "vite";

const webviewLog = resolve(import.meta.dirname, "src-tauri/target.nosync/dev-app/webview.log");

/** Receives console output forwarded by src/devlog.js (dev server only). */
function webviewLogPlugin() {
  return {
    name: "emendo-webview-log",
    configureServer(server) {
      mkdirSync(dirname(webviewLog), { recursive: true });
      server.middlewares.use("/__dev/log", (req, res) => {
        let body = "";
        req.on("data", (chunk) => (body += chunk));
        req.on("end", () => {
          try {
            const { label, level, message } = JSON.parse(body);
            appendFileSync(webviewLog, `${new Date().toISOString().slice(11, 23)} [${label}] ${level}: ${message}\n`);
          } catch {}
          res.statusCode = 204;
          res.end();
        });
      });
    },
  };
}

export default defineConfig({
  plugins: [webviewLogPlugin()],
  server: {
    host: "127.0.0.1",
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
});
