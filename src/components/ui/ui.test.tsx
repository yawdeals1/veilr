import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Badge, Button, Card, Input, Select, Tabs, Toggle } from "./index";

describe("ui primitives", () => {
  it("Button defaults to type=button and fires onClick", async () => {
    const onClick = vi.fn();
    render(<Button onClick={onClick}>Go</Button>);
    const b = screen.getByRole("button", { name: "Go" });
    expect(b).toHaveAttribute("type", "button");
    await userEvent.click(b);
    expect(onClick).toHaveBeenCalledOnce();
  });

  it("Toggle is a switch that reports the next state", async () => {
    const onChange = vi.fn();
    render(<Toggle label="Click-through" checked={false} onChange={onChange} />);
    const t = screen.getByRole("switch", { name: "Click-through" });
    expect(t).toHaveAttribute("aria-checked", "false");
    await userEvent.click(t);
    expect(onChange).toHaveBeenCalledWith(true);
  });

  it("Input marks invalid state", () => {
    render(<Input aria-label="Key" invalid />);
    expect(screen.getByLabelText("Key")).toHaveAttribute("aria-invalid", "true");
  });

  it("Select emits the typed value", async () => {
    const onChange = vi.fn();
    render(
      <Select
        aria-label="Tier"
        value="fast"
        onChange={onChange}
        options={[
          { value: "fast", label: "Fast" },
          { value: "smart", label: "Smart" },
        ]}
      />,
    );
    await userEvent.selectOptions(screen.getByLabelText("Tier"), "smart");
    expect(onChange).toHaveBeenCalledWith("smart");
  });

  it("Tabs switch with click and arrow keys", async () => {
    function Harness() {
      const [v, setV] = useState<"a" | "b">("a");
      return (
        <Tabs
          label="Sections"
          value={v}
          onChange={setV}
          items={[
            { value: "a", label: "Alpha", content: <p>Alpha panel</p> },
            { value: "b", label: "Beta", content: <p>Beta panel</p> },
          ]}
        />
      );
    }
    render(<Harness />);
    expect(screen.getByRole("tabpanel")).toHaveTextContent("Alpha panel");
    await userEvent.click(screen.getByRole("tab", { name: "Beta" }));
    expect(screen.getByRole("tabpanel")).toHaveTextContent("Beta panel");
    screen.getByRole("tab", { name: "Beta" }).focus();
    await userEvent.keyboard("{ArrowRight}");
    expect(screen.getByRole("tabpanel")).toHaveTextContent("Alpha panel");
  });

  it("Card and Badge render children", () => {
    render(
      <Card translucent>
        <Badge tone="success">ok</Badge>
      </Card>,
    );
    expect(screen.getByText("ok")).toBeInTheDocument();
  });
});
