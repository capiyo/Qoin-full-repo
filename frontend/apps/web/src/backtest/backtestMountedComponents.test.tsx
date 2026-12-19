import React from "react";
import test from "node:test";
import assert from "node:assert/strict";
import { act, create } from "react-test-renderer";
import BacktestDiagnosticsPanel from "./BacktestDiagnosticsPanel";
import BacktestWalkForwardControls from "./BacktestWalkForwardControls";

function textOf(node: any): string {
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(textOf).join("");
  return node?.children ? textOf(node.children) : "";
}

test("mounted results view renders replay output, sorts fills and opens the selected decision", () => {
  let opened = "";
  let renderer: ReturnType<typeof create> | null = null;
  act(() => {
    renderer = create(<BacktestDiagnosticsPanel
      diagnostics={{sortino_ratio:1.2,calmar_ratio:0.8,drawdown_series:[{drawdown_pct:1},{drawdown_pct:2}]}}
      fills={[{ts_ms:1,price:100,quantity:1,realized_pnl:2},{ts_ms:2,price:90,quantity:2,realized_pnl:-1}]}
      decisions={[{decision_event_id:"decision-1",decision_at_ms:1,action:"buy",score:0.7,warmup_complete:true,vector_state:{variables:[]}}]}
      onOpenDecision={id=>{opened=id;}}
      currency="USD"
      quantityLabel="Shares"
    />);
  });
  const buttons = renderer!.root.findAllByType("button");
  assert.ok(buttons.some(button=>textOf(button.props.children).includes("Price")));
  assert.ok(textOf(renderer!.toJSON()).includes("Execution diagnostics"));
  const openButton = buttons.find(button=>textOf(button.props.children)==="Open");
  assert.ok(openButton);
  act(() => openButton!.props.onClick());
  assert.equal(opened,"decision-1");
  act(() => {
    const priceButton = renderer!.root.findAllByType("button").find(button=>textOf(button.props.children).includes("Price"));
    priceButton!.props.onClick();
  });
  assert.ok(renderer!.root.findAllByType("button").some(button=>textOf(button.props.children).includes("Price ↓")));
  act(() => renderer!.unmount());
});

test("mounted walk-forward controls update configuration and invoke both replay actions", () => {
  const changes: Array<[string,unknown]> = [];
  let feeSweepRuns=0;
  let walkForwardRuns=0;
  let renderer: ReturnType<typeof create> | null = null;
  act(() => {
    renderer = create(<BacktestWalkForwardControls
      trainDays={30} evaluateDays={7} stepDays={7} holdoutDays={14} foldCount={3}
      carryState={false} feeSweepValues="5,10,15" busy={false} feeSweepBusy={false}
      walkForwardBusy={false} historicalProvidersLoading={false} providerAvailable={true}
      walkForwardError="" walkForwardStatus={null}
      onTrainDays={value=>changes.push(["train",value])}
      onEvaluateDays={value=>changes.push(["evaluate",value])}
      onStepDays={value=>changes.push(["step",value])}
      onHoldoutDays={value=>changes.push(["holdout",value])}
      onFoldCount={value=>changes.push(["folds",value])}
      onCarryState={value=>changes.push(["carry",value])}
      onFeeSweepValues={value=>changes.push(["fees",value])}
      onRunFeeSweep={()=>feeSweepRuns++}
      onRunWalkForward={()=>walkForwardRuns++}
    />);
  });
  const inputs = renderer!.root.findAllByType("input");
  act(() => inputs[0].props.onChange({target:{value:"45"}}));
  act(() => inputs[5].props.onChange({target:{checked:true}}));
  assert.deepEqual(changes,[["train",45],["carry",true]]);
  const buttons = renderer!.root.findAllByType("button");
  act(() => buttons.find(button=>textOf(button.props.children).includes("fee sweep"))!.props.onClick());
  act(() => buttons.find(button=>textOf(button.props.children).includes("walk-forward validation"))!.props.onClick());
  assert.equal(feeSweepRuns,1);
  assert.equal(walkForwardRuns,1);
  act(() => renderer!.unmount());
});
