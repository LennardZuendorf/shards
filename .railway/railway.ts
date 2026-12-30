import { defineRailway, project, service, volume } from "railway/iac";

export default defineRailway((context) => {
  const data = volume("shards-data", { sizeMB: 2048 });
  const hub = service("shards-server", {
    build: { builder: "DOCKERFILE", dockerfilePath: "crates/shards-server/Dockerfile" },
    deploy: { sleepApplication: false },
    healthcheck: "/health",
    healthcheckTimeout: 300,
    replicas: 1,
    volumeMounts: { "/data": data },
    startCommand: '/bin/sh -c "chown 10001:10001 /data && exec setpriv --reuid=10001 --regid=10001 --clear-groups shards-server serve"',
    env: {
      PORT: "8080",
      RAILWAY_RUN_UID: "0",
      RAILWAY_DEPLOYMENT_OVERLAP_SECONDS: "0",
      RAILWAY_DEPLOYMENT_DRAINING_SECONDS: "60",
    },
  });
  return project(context.projectName ?? "shards-server", {
    variables: {
      ignore: [
        "shards-server/ADMIN_SECRET",
        "shards-server/TODOIST_TOKEN",
        "shards-server/TODOIST_TOKEN_FILE",
        "shards-server/SHARDS_TODOIST_CREDENTIAL_KEY",
      ],
    },
    resources: [hub, data],
  });
});
