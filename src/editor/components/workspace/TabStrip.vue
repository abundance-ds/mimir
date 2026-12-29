<template>
    <PaneTabStrip v-bind="$attrs" ref="stripEl" label="Open editor tabs" multiple @wheel="hideTooltip()"
        :style="dragState.active ? { '--drag-tab-w': dragTabWidth + 'px' } : {}">
            <PaneTab
                v-for="(tab, i) in tabs"
                :key="tab.id"
                class="file-tab-wrap" :selected="activeTab === i" :label="tab.name"
                :grouped="selectedTabIds.has(tab.id)"
                @contextmenu.prevent.stop="openTabMenu(tab, $event)"
                :class="[
                    dragState.active && dragState.fromIndex === i ? 'tab-dragging' : '',
                    dragState.dropTarget === i ? 'tab-drop-gap' : '',
                ]"
            >
              <PaneTabButton
                class="file-tab" :selected="activeTab === i || selectedTabIds.has(tab.id)"
                :class="[
                    activeTab === i ? 'tab-active' : 'tab-inactive',
                    ['review', 'git-review'].includes(tab.type) ? 'tab-review' : '',
                    tab.preview ? 'italic' : '',
                ]"
                :aria-label="tab.name"
                aria-haspopup="menu"
                :aria-describedby="tooltip.visible && tooltip.index === i ? 'editor-tab-tooltip' : undefined"
                :tabindex="activeTab === i ? 0 : -1"
                @mouseenter="scheduleTooltip(i, $event.currentTarget)"
                @mouseleave="hideTooltip(i)"
                @focus="showTooltip(i, $event.currentTarget)"
                @blur="hideTooltip(i)"
                @pointerdown="onPointerDown(i, $event)"
                @keydown="onTabKeydown(tab, $event)"
                @keydown.left.prevent.stop="selectKeyboardTab(i, -1)"
                @keydown.right.prevent.stop="selectKeyboardTab(i, 1)"
                @keydown.home.prevent.stop="selectKeyboardTab(i, -i)"
                @keydown.end.prevent.stop="selectKeyboardTab(i, tabs.length - 1 - i)"
                @keydown.enter.prevent.stop="selectKeyboardTab(i, 0)"
                @keydown.space.prevent.stop="selectKeyboardTab(i, 0)"
              >
                <IconCheck v-if="selectedTabIds.has(tab.id)" :size="12" class="shrink-0" aria-hidden="true" />
                <span class="tab-name flex-1 min-w-0" aria-hidden="true">
                    <span class="tab-name-leading">{{ splitTabName(tab.name).leading }}</span>
                    <span v-if="splitTabName(tab.name).trailing" class="tab-name-trailing">{{ splitTabName(tab.name).trailing }}</span>
                </span>
                <span
                    v-if="tab.dirty"
                    class="w-[5px] h-[5px] rounded-full shrink-0"
                    :class="
                        tab.saveTone === 'failed' ? 'bg-rem' : 'bg-accent'
                    "
                    :title="
                        tab.saveTone === 'failed'
                            ? 'Save failed'
                            : 'Unsaved changes'
                    "
                ></span>
              </PaneTabButton>
              <PaneTabClose :label="tab.name" @close="$emit('close-tab', i)" />
            </PaneTab>
        <template #trailing>
        <button
            class="pane-icon-button no-drag self-center"
            aria-label="New tab"
            title="New tab"
            @click="$emit('add-tab')"
        >
            <IconPlus :size="15" :stroke-width="1.8" />
        </button>
        <span class="hidden">
            <WorkbenchMenu ref="tabMenu" label="Tab actions" compact :items="menuItems" @select="runTabAction" />
        </span>
        </template>
    </PaneTabStrip>

    <Teleport to="body">
        <Transition name="tab-tooltip">
            <div
                v-if="tooltip.visible"
                id="editor-tab-tooltip"
                ref="tooltipEl"
                role="tooltip"
                class="editor-tab-tooltip"
                :style="{ left: `${tooltip.left}px`, top: `${tooltip.top}px` }"
            >
                <span class="editor-tab-tooltip-name">{{ tooltip.name }}</span>
                <span v-if="tooltip.directory" class="editor-tab-tooltip-directory">{{ tooltip.directory }}</span>
            </div>
        </Transition>
    </Teleport>
</template>

<script setup>
import { IconCheck, IconPlus } from "@tabler/icons-vue";
import { computed, ref, reactive, watch, nextTick, onUnmounted } from "vue";
import { platformKind, primaryModifierPressed } from "../../../shared/platform.js";
import { dirname } from "../../../shared/utils/path.js";
import { splitTabName } from "../../tabPresentation.js";
import WorkbenchMenu from "../../../mimir/components/WorkbenchMenu.vue";

import PaneTab from "../../../shared/ui/chrome/PaneTab.vue";
import PaneTabButton from "../../../shared/ui/chrome/PaneTabButton.vue";
import PaneTabClose from "../../../shared/ui/chrome/PaneTabClose.vue";
import PaneTabStrip from "../../../shared/ui/chrome/PaneTabStrip.vue";
defineOptions({ inheritAttrs: false });

const DRAG_THRESHOLD = 5;

const props = defineProps({
    tabs: { type: Array, required: true },
    activeTab: { type: Number, default: 0 },
    selectedTabIds: { type: Set, default: () => new Set() },
    arrivedTabIndex: { type: Number, default: -1 },
});

const emit = defineEmits([
    "select-tab",
    "close-tab",
    "clear-selection",
    "tab-action",
    "add-tab",
    "reorder-tab",
]);

const stripEl = ref(null);

const tooltipEl = ref(null);
const tooltip = reactive({
    visible: false,
    index: -1,
    name: "",
    directory: "",
    left: 0,
    top: 0,
});
let tooltipTimer = null;
const tabMenu = ref(null);
const contextId = ref(null);
const contextTab = computed(() => props.tabs.find(tab => tab.id === contextId.value));
const closeShortcut = platformKind() === "macos" ? "⌘W" : "Ctrl+W";
const menuItems = computed(() => {
    const tab = contextTab.value;
    if (!tab) return [];
    const count = props.selectedTabIds.has(tab.id) ? props.selectedTabIds.size : 1;
    const items = [];
    if (count === 1 && tab.path) {
        items.push({ id: "copy-path", label: "Copy Path" });
        if (tab.relativePath) items.push({ id: "copy-relative-path", label: "Copy Relative Path" });
        items.push({ id: "reveal", label: "Reveal in Finder" });
    }
    items.push({
        id: "close", label: count > 1 ? `Close ${count} Tabs` : "Close",
        detail: closeShortcut, separatorBefore: items.length > 0,
    });
    if (props.tabs.length > 1) {
        items.push({ id: "close-others", label: "Close Others", disabled: count === props.tabs.length });
        if (count === 1) items.push({ id: "close-all", label: "Close All" });
    }
    return items;
});

const dragState = reactive({
    fromIndex: -1,
    dropTarget: -1,
    active: false,
});

let startX = 0;
let startY = 0;
let ghostEl = null;
const dragTabWidth = ref(0);
let bodyAffordanceActive = false;
let previousBodyCursor = "";
let previousBodyUserSelect = "";

function getScrollEl() {
    return stripEl.value?.scroll;
}


watch(
    () => props.activeTab,
    () => {
        nextTick(() => {
            const buttons = getTabButtons();
            const active = buttons[props.activeTab];
            if (active && getScrollEl()) {
                active.closest('.pane-tab').scrollIntoView({
                    behavior: "auto",
                    block: "nearest",
                    inline: "nearest",
                });
            }
        });
    },
);

watch([() => props.tabs.length, () => props.tabs[props.activeTab]?.id], () => {
    tabMenu.value?.close();
});
watch(contextTab, tab => { if (!tab) tabMenu.value?.close(); });

function getTabButtons() {
    if (!stripEl.value) return [];
    return Array.from(stripEl.value.$el.querySelectorAll("button.file-tab"));
}

function positionTooltip(anchor) {
    const tooltipNode = tooltipEl.value;
    if (!anchor || !tooltipNode) return;
    const anchorRect = anchor.getBoundingClientRect();
    const tooltipRect = tooltipNode.getBoundingClientRect();
    const edgeGap = 8;
    const halfWidth = tooltipRect.width / 2;
    const viewportWidth = window.innerWidth || document.documentElement.clientWidth;
    tooltip.left = Math.min(
        viewportWidth - halfWidth - edgeGap,
        Math.max(halfWidth + edgeGap, anchorRect.left + anchorRect.width / 2),
    );
    tooltip.top = anchorRect.bottom + 6;
}

function needsTooltip(tab, anchor) {
    const leading = anchor?.querySelector(".tab-name-leading");
    const clipped = Boolean(leading && leading.scrollWidth > leading.clientWidth);
    const duplicateName = props.tabs.some((candidate) => (
        candidate.id !== tab.id && candidate.name === tab.name
    ));
    return clipped || duplicateName;
}

function openTooltip(index, anchor) {
    const tab = props.tabs[index];
    if (!tab || dragState.active || !needsTooltip(tab, anchor)) return;
    tooltip.index = index;
    tooltip.name = tab.name;
    tooltip.directory = tab.path ? dirname(tab.path) : "";
    tooltip.visible = true;
    nextTick(() => positionTooltip(anchor));
}

function scheduleTooltip(index, anchor) {
    clearTimeout(tooltipTimer);
    tooltipTimer = setTimeout(() => openTooltip(index, anchor), 240);
}

function showTooltip(index, anchor) {
    clearTimeout(tooltipTimer);
    openTooltip(index, anchor);
}

function hideTooltip(index) {
    clearTimeout(tooltipTimer);
    tooltipTimer = null;
    if (index !== undefined && tooltip.index !== index) return;
    tooltip.visible = false;
    tooltip.index = -1;
}

function openTabMenu(tab, event) {
    hideTooltip();
    cancelDrag();
    if (props.selectedTabIds.size && !props.selectedTabIds.has(tab.id)) emit("clear-selection");
    contextId.value = tab.id;
    tabMenu.value?.show(event);
}

function runTabAction(action) {
    if (contextTab.value) emit("tab-action", { action, id: contextId.value });
}

function onTabKeydown(tab, event) {
    if (event.isComposing) return;
    if (event.key === "Escape" && props.selectedTabIds.size) {
        event.preventDefault();
        event.stopPropagation();
        emit("clear-selection");
        getTabButtons()[props.activeTab]?.focus();
    } else if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
        event.preventDefault();
        const currentTarget = event.currentTarget.closest(".pane-tab");
        const { left, bottom } = currentTarget.getBoundingClientRect();
        openTabMenu(tab, { currentTarget, clientX: left, clientY: bottom });
    }
}

/* ── Ghost ── */

function snapGhost(tabEl, targetBtn) {
    if (!ghostEl) {
        ghostEl = tabEl.closest('.pane-tab').cloneNode(true);
        ghostEl.className = "pane-tab selected pane-tab-drag-preview snapped";
        ghostEl.style.width = `${dragTabWidth.value}px`;
        ghostEl.setAttribute('aria-hidden', 'true');
        ghostEl.inert = true;
        document.body.appendChild(ghostEl);
    }
    if (!ghostEl.classList.contains("snapped")) {
        ghostEl.classList.remove("floating");
        ghostEl.classList.add("snapped");
    }
    const r = targetBtn.closest('.pane-tab').getBoundingClientRect();
    ghostEl.style.left = `${r.left - dragTabWidth.value}px`;
    ghostEl.style.top = `${r.top}px`;
}

function snapGhostAfterLast(tabEl, lastBtn) {
    if (!ghostEl) {
        ghostEl = tabEl.closest('.pane-tab').cloneNode(true);
        ghostEl.className = "pane-tab selected pane-tab-drag-preview snapped";
        ghostEl.style.width = `${dragTabWidth.value}px`;
        ghostEl.setAttribute('aria-hidden', 'true');
        ghostEl.inert = true;
        document.body.appendChild(ghostEl);
    }
    if (!ghostEl.classList.contains("snapped")) {
        ghostEl.classList.remove("floating");
        ghostEl.classList.add("snapped");
    }
    const r = lastBtn.closest('.pane-tab').getBoundingClientRect();
    ghostEl.style.left = `${r.right + 2}px`;
    ghostEl.style.top = `${r.top}px`;
}

function removeGhost() {
    if (ghostEl) {
        ghostEl.remove();
        ghostEl = null;
    }
}

/* ── Pointer handlers ── */


function onPointerDown(index, e) {
    if (e.button !== 0 || (e.ctrlKey && platformKind() === "macos")) return;
    hideTooltip();
    cancelDrag();
    if (e.shiftKey || primaryModifierPressed(e)) {
        e.preventDefault();
        e.currentTarget.focus({ preventScroll: true });
        emit("select-tab", index, e.shiftKey ? "range" : "toggle");
        return;
    }
    if (props.tabs[index]?.type && props.tabs[index].type !== "file") {
        emit("select-tab", index);
        return;
    }

    const tabEl = getTabButtons()[index];
    dragTabWidth.value = tabEl ? tabEl.closest('.pane-tab').offsetWidth : 92;
    dragState.fromIndex = index;
    dragState.dropTarget = -1;
    dragState.active = false;
    startX = e.clientX;
    startY = e.clientY;

    document.addEventListener("pointermove", onPointerMove);
    document.addEventListener("pointerup", onPointerUp);
    document.addEventListener("pointercancel", onPointerCancel);
    document.addEventListener("keydown", onKeyDown);
}

function onPointerMove(e) {
    const dx = e.clientX - startX;
    const dy = e.clientY - startY;

    if (!dragState.active) {
        if (Math.abs(dx) < DRAG_THRESHOLD && Math.abs(dy) < DRAG_THRESHOLD)
            return;
        dragState.active = true;
        beginBodyAffordance();
    }

    const tabEl = getTabButtons()[dragState.fromIndex];
    if (!tabEl) return;

    const buttons = getTabButtons();
    let target = -1;

    for (let i = 0; i < buttons.length; i++) {
        const rect = buttons[i].closest('.pane-tab').getBoundingClientRect();
        const mid = rect.left + rect.width / 2;
        if (e.clientX < mid) {
            target = i;
            break;
        }
    }
    if (target === -1) target = buttons.length;

    // Always snap ghost to where the tab would land
    if (target === dragState.fromIndex || target === dragState.fromIndex + 1) {
        dragState.dropTarget = dragState.fromIndex;
    } else {
        dragState.dropTarget = target;
    }

    const snapTarget = buttons[dragState.dropTarget];
    if (snapTarget) {
        snapGhost(tabEl, snapTarget);
    } else if (buttons.length > 0) {
        snapGhostAfterLast(tabEl, buttons[buttons.length - 1]);
    }
}

function onPointerUp() {
    removeListeners();
    removeGhost();

    if (!dragState.active) {
        const idx = dragState.fromIndex;
        resetDrag();
        emit("select-tab", idx);
        return;
    }

    const from = dragState.fromIndex;

    if (dragState.dropTarget >= 0) {
        let to = dragState.dropTarget;
        if (from < to) to -= 1;
        resetDrag();
        if (from !== to) {
            emit("reorder-tab", from, to);
        }
        return;
    }

    resetDrag();
}

function onKeyDown(e) {
    if (e.key === "Escape" && dragState.fromIndex >= 0) {
        e.preventDefault();
        cancelDrag();
    }
}

function onPointerCancel() {
    cancelDrag();
}

function selectKeyboardTab(index, delta) {
    if (!props.tabs.length) return;
    const next = (index + delta + props.tabs.length) % props.tabs.length;
    emit("select-tab", next);
    nextTick(() => getTabButtons()[next]?.focus());
}

function removeListeners() {
    document.removeEventListener("pointermove", onPointerMove);
    document.removeEventListener("pointerup", onPointerUp);
    document.removeEventListener("pointercancel", onPointerCancel);
    document.removeEventListener("keydown", onKeyDown);
}

function beginBodyAffordance() {
    if (!document.body || bodyAffordanceActive) return;
    previousBodyCursor = document.body.style.cursor;
    previousBodyUserSelect = document.body.style.userSelect;
    document.body.style.cursor = "grabbing";
    document.body.style.userSelect = "none";
    bodyAffordanceActive = true;
}

function endBodyAffordance() {
    if (!document.body || !bodyAffordanceActive) return;
    document.body.style.cursor = previousBodyCursor;
    document.body.style.userSelect = previousBodyUserSelect;
    bodyAffordanceActive = false;
}

function cancelDrag() {
    removeListeners();
    resetDrag();
}

function resetDrag() {
    dragState.fromIndex = -1;
    dragState.dropTarget = -1;
    dragState.active = false;
    endBodyAffordance();
    removeGhost();
}

onUnmounted(() => {
    hideTooltip();
    cancelDrag();
});
</script>

<style scoped>
.tab-name {
    display: flex;
    align-items: baseline;
    overflow: hidden;
}

.tab-name-leading {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
}

.tab-name-trailing {
    flex: 0 0 auto;
}

/* Drag states */
.tab-dragging {
    flex: 0 0 0 !important;
    width: 0 !important;
    min-width: 0 !important;
    padding: 0 !important;
    overflow: hidden !important;
    opacity: 0 !important;
    pointer-events: none;
}

.tab-drop-gap {
    margin-left: var(--drag-tab-w, 80px);
}

.editor-tab-tooltip {
    position: fixed;
    z-index: 100;
    display: flex;
    max-width: min(440px, calc(100vw - 16px));
    transform: translateX(-50%);
    flex-direction: column;
    gap: 2px;
    padding: 6px 8px;
    border: 1px solid var(--color-rule);
    border-radius: 4px;
    background: var(--color-surface);
    color: var(--color-ink);
    box-shadow: 0 4px 12px color-mix(in srgb, var(--color-chrome) 45%, transparent);
    pointer-events: none;
}

.editor-tab-tooltip-name,
.editor-tab-tooltip-directory {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
}

.editor-tab-tooltip-name {
    font-family: var(--font-mono);
    font-size: 11px;
}

.editor-tab-tooltip-directory {
    color: var(--color-ink-3);
    font-family: var(--font-mono);
    font-size: 9px;
}

.tab-tooltip-enter-active,
.tab-tooltip-leave-active {
    transition: opacity 90ms ease, transform 90ms ease;
}

.tab-tooltip-enter-from,
.tab-tooltip-leave-to {
    opacity: 0;
    transform: translate(-50%, -2px);
}

@media (prefers-reduced-motion: reduce) {
    .tab-tooltip-enter-active,
    .tab-tooltip-leave-active {
        transition: none;
    }
}
</style>
