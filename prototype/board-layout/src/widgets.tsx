// THROWAWAY PROTOTYPE for the ticket "MUI after the farm look".
// Question: do simple controls (button, text input, checkbox) stay native elements restyled with CSS,
// or does every control go through a Base UI widget? Same form twice, same pixel CSS, side by side.
import { useState } from 'react';
import { Button } from '@base-ui/react/button';
import { Input } from '@base-ui/react/input';
import { Checkbox } from '@base-ui/react/checkbox';
import '@fontsource/vt323';
import '@fontsource/press-start-2p';
import './handmade.css';
import './widgets.css';

type Form = { name: string; hide: boolean; saves: number };
const start: Form = { name: 'orchard-web', hide: true, saves: 0 };

const NATIVE_CODE = `<input className="wc-input" value={name} onChange={...} />
<input type="checkbox" className="wc-check" checked={hide} onChange={...} />
<button className="px-btn good" onClick={save}>Save</button>`;

const WIDGET_CODE = `<Input className="wc-input" value={name} onValueChange={...} />
<Checkbox.Root className="wc-check" checked={hide} onCheckedChange={...}>
  <Checkbox.Indicator className="wc-tick" />
</Checkbox.Root>
<Button className="px-btn good" onClick={save}>Save</Button>`;

function Column({ title, note, code, children, form }: { title: string; note: string; code: string; children: React.ReactNode; form: Form }) {
  return (
    <div className="px-panel wc-col">
      <h2>{title}</h2>
      <small>{note}</small>
      <div className="wc-form">{children}</div>
      <pre className="wc-code">{code}</pre>
      <small>state: {JSON.stringify(form)}</small>
    </div>
  );
}

export function WidgetControls() {
  const [a, setA] = useState(start);
  const [b, setB] = useState(start);
  return (
    <div className="px wc">
      <div className="px-bar"><h1>Simple controls: native or widget?</h1></div>
      <div className="wc-grid">
        <Column title="A. Native, restyled" note="Plain HTML elements. The pixel look is CSS only." code={NATIVE_CODE} form={a}>
          <label className="wc-row">Name <input className="wc-input" value={a.name} onChange={(e) => setA({ ...a, name: e.target.value })} /></label>
          <label className="wc-row"><input type="checkbox" className="wc-check" checked={a.hide} onChange={(e) => setA({ ...a, hide: e.target.checked })} /> Hide others' items</label>
          <label className="wc-row"><input type="checkbox" className="wc-check" disabled /> Disabled option</label>
          <div className="wc-row">
            <button className="px-btn good" onClick={() => setA({ ...a, saves: a.saves + 1 })}>Save</button>
            <button className="px-btn" onClick={() => setA(start)}>Reset</button>
            <button className="px-btn" disabled>Disabled</button>
          </div>
        </Column>
        <Column title="B. Everything a widget" note="Base UI Input, Checkbox and Button, same CSS classes." code={WIDGET_CODE} form={b}>
          <label className="wc-row">Name <Input className="wc-input" value={b.name} onValueChange={(name) => setB({ ...b, name })} /></label>
          <label className="wc-row">
            <Checkbox.Root className="wc-check" checked={b.hide} onCheckedChange={(hide) => setB({ ...b, hide })}><Checkbox.Indicator className="wc-tick" /></Checkbox.Root> Hide others' items
          </label>
          <label className="wc-row">
            <Checkbox.Root className="wc-check" disabled><Checkbox.Indicator className="wc-tick" /></Checkbox.Root> Disabled option
          </label>
          <div className="wc-row">
            <Button className="px-btn good" onClick={() => setB({ ...b, saves: b.saves + 1 })}>Save</Button>
            <Button className="px-btn" onClick={() => setB(start)}>Reset</Button>
            <Button className="px-btn" disabled>Disabled</Button>
          </div>
        </Column>
      </div>
    </div>
  );
}
