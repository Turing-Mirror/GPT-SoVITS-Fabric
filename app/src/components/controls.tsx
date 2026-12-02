/** 组件实现在 TRM UI（vendor: ../trm）。产品侧只经这里引用，换实现时页面不用改。 */
import { useState } from "react";
import { BottomSheet, Dropdown, Icon } from "../trm";
import { t } from "../i18n";
import { useLanLayout } from "../lib/layout";

export { Field, RangeBar, Slider, SliderValue, Toggle } from "../trm";

/** 下拉选择。用 TRM 的 Dropdown 代替原生 select，与 RVC Fabric 一致。
 *  已保存的值不在列表里时保留并注明，空列表时显示占位项。
 *  网页端手机布局（isLan 且宽小于 768px）下改为底部选项面板。 */
export function Select<T extends string = string>({
  value,
  options,
  onChange,
  full = false,
  width,
  disabled = false,
  ariaLabel,
}: {
  value: T;
  options: { id: T; label: string }[];
  onChange: (v: T) => void;
  full?: boolean;
  width?: number;
  disabled?: boolean;
  ariaLabel?: string;
}) {
  const layout = useLanLayout();
  const [open, setOpen] = useState(false);
  const missing = Boolean(value) && !options.some((o) => o.id === value);
  const list: { id: T; label: string }[] = [
    ...(options.length === 0 && !missing ? [{ id: "" as T, label: t("ui.select.empty") }] : []),
    ...(missing ? [{ id: value, label: `${value}${t("ui.select.missing")}` }] : []),
    ...options,
  ];

  if (layout.isPhone) {
    const current = list.find((o) => o.id === value) ?? list[0];
    return (
      <>
        <button
          type="button"
          role="combobox"
          aria-haspopup="listbox"
          aria-expanded={open}
          aria-label={ariaLabel}
          disabled={disabled}
          onClick={() => {
            if (!disabled) setOpen(true);
          }}
          className={[
            "lan-select-trigger inline-flex items-center gap-2 min-w-0 max-w-full min-h-[44px]",
            "text-[13px] text-[var(--ink)] bg-transparent pl-3.5 pr-2.5 rounded-[var(--rs)] border-0 cursor-pointer",
            "shadow-[inset_0_0_0_1px_var(--line)] transition-[transform,opacity] duration-200 ease-[var(--ease)]",
            "focus-visible:outline-none focus-visible:shadow-[inset_0_0_0_1px_var(--focus-line)]",
            "disabled:opacity-50 disabled:cursor-default",
            full || Boolean(width) ? "w-full" : "",
          ].join(" ")}
        >
          <span className="truncate flex-1 text-left">{current?.label ?? value}</span>
          <Icon
            name="down"
            size={14}
            className={`flex-none text-[var(--meta)] transition-transform duration-200 ease-[var(--ease)] ${open ? "rotate-180" : ""}`}
          />
        </button>
        <BottomSheet
          open={open}
          onClose={() => setOpen(false)}
          label={ariaLabel || current?.label || t("ui.select.empty")}
        >
          <div role="listbox" aria-label={ariaLabel} className="px-3 pb-4 flex flex-col gap-1">
            {list.map((o) => {
              const selected = o.id === value;
              return (
                <button
                  key={o.id}
                  type="button"
                  role="option"
                  aria-selected={selected}
                  onClick={() => {
                    setOpen(false);
                    if (o.id !== value) onChange(o.id);
                  }}
                  className={[
                    "lan-option-item w-full min-h-[44px] px-3.5 py-2.5 rounded-[var(--rs)] border-0 text-left text-[15px] flex items-center gap-3 cursor-pointer",
                    selected
                      ? "bg-[var(--accent-soft)] text-[var(--accent-text)] font-medium"
                      : "bg-transparent text-[var(--ink)]",
                  ].join(" ")}
                >
                  <span className="flex-1 min-w-0 break-words">{o.label}</span>
                  {selected ? <Icon name="check" size={16} className="flex-none text-[var(--accent)]" /> : null}
                </button>
              );
            })}
          </div>
        </BottomSheet>
      </>
    );
  }

  return (
    <div
      className={[full ? "w-full" : "inline-flex", disabled ? "opacity-50 pointer-events-none" : ""].join(" ")}
      style={width ? { minWidth: width } : undefined}
      aria-disabled={disabled || undefined}
    >
      <Dropdown value={value} options={list} onChange={onChange} full={full || Boolean(width)} label={ariaLabel} />
    </div>
  );
}
