import { useState } from "react";
import type { ServerConfig } from "../bindings";
import { saveSettings, useSettings } from "../settings";
import { closeSheet } from "../ui";
import { Field, FieldRow, FormSheet, TextField } from "./Form";
import { GlobeIcon } from "./Icons";

/**
 * Adds another appd on the local network and switches to it. The password is
 * kept in this app's settings on this computer.
 */
export function AddServerForm() {
  const settings = useSettings();
  const [name, setName] = useState("");
  const [host, setHost] = useState("");
  const [port, setPort] = useState("47820");
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [isSaving, setIsSaving] = useState(false);

  const save = async () => {
    const trimmedHost = host.trim();
    const portNumber = Number(port.trim());
    if (!trimmedHost) return setError("Enter the server’s IP address.");
    if (!Number.isInteger(portNumber) || portNumber < 1 || portNumber > 65535) {
      return setError("The port must be between 1 and 65535.");
    }
    if (!password) return setError("Enter the password set on the server.");
    const server: ServerConfig = {
      id:
        typeof crypto.randomUUID === "function"
          ? crypto.randomUUID()
          : `${Date.now()}-${Math.random()}`,
      name: name.trim() || trimmedHost,
      host: trimmedHost,
      port: portNumber,
      password,
    };
    setIsSaving(true);
    const ok = await saveSettings({
      servers: [...settings.servers, server],
      activeServer: server.id,
    });
    setIsSaving(false);
    if (ok) window.location.reload();
  };

  return (
    <FormSheet
      icon={<GlobeIcon size={16} />}
      title="Add Server"
      subtitle="Another appd on your local network."
      hint="↩ to connect"
      error={error}
      primaryTitle="Connect"
      isPrimaryDisabled={!host.trim() || !password || isSaving}
      width={520}
      onCancel={closeSheet}
      onSubmit={() => void save()}
    >
      <Field title="Name" note="optional">
        {(id) => (
          <TextField
            id={id}
            value={name}
            onChange={setName}
            placeholder="Office PC"
            autoFocus
          />
        )}
      </Field>
      <FieldRow>
        <Field title="IP address or name">
          {(id) => (
            <TextField
              id={id}
              value={host}
              onChange={setHost}
              placeholder="192.168.1.20"
              isMonospaced
            />
          )}
        </Field>
        <Field title="Port" width={110}>
          {(id) => (
            <TextField
              id={id}
              value={port}
              onChange={setPort}
              placeholder="47820"
              isMonospaced
            />
          )}
        </Field>
      </FieldRow>
      <Field title="Password" hint="Set in Settings › Remote on the server.">
        {(id) => (
          <TextField
            id={id}
            type="password"
            value={password}
            onChange={setPassword}
            placeholder="Password"
          />
        )}
      </Field>
    </FormSheet>
  );
}
