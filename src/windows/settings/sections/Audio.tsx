import { useEffect, useId, useState } from "react";
import { Select, Toggle } from "@/components/ui";
import { asUserError, events, ipc } from "@/lib/ipc";
import type { AudioDevice } from "@/lib/bindings/AudioDevice";
import type { AudioDevices } from "@/lib/bindings/AudioDevices";
import type { AudioLevels } from "@/lib/bindings/AudioLevels";
import type { AudioSettings } from "@/lib/bindings/AudioSettings";
import { ErrorText, Group, Meter, Row, Section } from "../fields";
import { useSettings } from "../store";

const DEFAULT = "";

function options(list: AudioDevice[], current: string | null, defaultLabel: string) {
  const def = list.find((d) => d.isDefault);
  return [
    { value: DEFAULT, label: def ? `${defaultLabel} (${def.name})` : defaultLabel },
    ...list.map((d) => ({ value: d.id, label: d.name })),
    // A saved device that is unplugged stays selected so the choice isn't lost.
    ...(current && !list.some((d) => d.id === current)
      ? [{ value: current, label: "Saved device (not connected)" }]
      : []),
  ];
}

/** Audio devices section: mic and output pickers, live levels, per-channel enable (F-AU-07). */
export function Audio() {
  const { settings, save } = useSettings();
  const audio = settings.audio;
  const [devices, setDevices] = useState<AudioDevices | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [levels, setLevels] = useState<AudioLevels>({ micRms: 0, systemRms: 0 });
  const micId = useId();
  const outId = useId();

  useEffect(() => {
    let alive = true;
    ipc.devicesList().then(
      (d) => alive && setDevices(d),
      (e) => alive && setError(asUserError(e).message),
    );
    // `audio://levels` arrives at 10 Hz (AUD-006); React batches the updates.
    const off = events.onAudioLevels((l) => alive && setLevels(l));
    return () => {
      alive = false;
      void off.then((f) => f());
    };
  }, []);

  const setAudio = (patch: Partial<AudioSettings>) =>
    void save((s) => ({ ...s, audio: { ...s.audio, ...patch } }));

  return (
    <Section
      title="Audio devices"
      description="Veilr hears you through your microphone and the other people through your computer's sound output."
    >
      {error && <ErrorText>Couldn't list audio devices. {error}</ErrorText>}
      <Group title="You (microphone)">
        <Row label="Listen to my microphone">
          <Toggle
            label="Listen to my microphone"
            checked={audio.micEnabled}
            onChange={(on) => setAudio({ micEnabled: on })}
          />
        </Row>
        <Row label="Microphone" htmlFor={micId}>
          <Select
            id={micId}
            className="w-72"
            value={audio.micDeviceId ?? DEFAULT}
            onChange={(v) => setAudio({ micDeviceId: v || null })}
            options={options(devices?.inputs ?? [], audio.micDeviceId, "Windows default")}
            disabled={!audio.micEnabled}
          />
        </Row>
        <Meter label="Microphone level" value={audio.micEnabled ? levels.micRms : 0} tone="success" />
      </Group>
      <Group title="Them (computer sound)">
        <Row label="Listen to computer sound">
          <Toggle
            label="Listen to computer sound"
            checked={audio.systemEnabled}
            onChange={(on) => setAudio({ systemEnabled: on })}
          />
        </Row>
        <Row
          label="Output device"
          hint="Pick the speakers or headphones your call plays through."
          htmlFor={outId}
        >
          <Select
            id={outId}
            className="w-72"
            value={audio.outputDeviceId ?? DEFAULT}
            onChange={(v) => setAudio({ outputDeviceId: v || null })}
            options={options(devices?.outputs ?? [], audio.outputDeviceId, "Windows default")}
            disabled={!audio.systemEnabled}
          />
        </Row>
        <Meter
          label="Computer sound level"
          value={audio.systemEnabled ? levels.systemRms : 0}
          tone="success"
        />
      </Group>
    </Section>
  );
}
