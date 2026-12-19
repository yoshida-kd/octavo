// The PDF viewer's controls, laid out as Refolio lays out its own: buttons in the editor's title bar,
// the page and the zoom in the status bar. The viewer (media/preview.js, Refolio's copy) answers the
// same messages in both extensions ({type:'zoom'|'history'|'thumbnails'|'goToPage'|'goToOutline'})
// and reports {type:'view'|'outline'|'history'}; PdfPanel keeps what it reported. Octavo adds the
// cursor-following button and a mark while a rebuild takes long.
import * as vscode from 'vscode';
import { PdfPanel } from './preview';

/** A rebuild shorter than this shows no mark (a save that answers at once should not flicker). */
const BUSY_AFTER_MS = 300;

export function registerViewerControls(): vscode.Disposable {
    const pageItem = vscode.window.createStatusBarItem('octavo.pdf.page', vscode.StatusBarAlignment.Right, 102);
    const zoomItem = vscode.window.createStatusBarItem('octavo.pdf.zoom', vscode.StatusBarAlignment.Right, 101);
    const busyItem = vscode.window.createStatusBarItem('octavo.pdf.busy', vscode.StatusBarAlignment.Right, 103);
    pageItem.name = vscode.l10n.t('Octavo PDF page');
    pageItem.tooltip = vscode.l10n.t('Go to Page');
    pageItem.command = 'octavo.pdf.goToPage';
    zoomItem.name = vscode.l10n.t('Octavo PDF zoom');
    zoomItem.tooltip = vscode.l10n.t('Select Zoom Level');
    zoomItem.command = 'octavo.pdf.selectZoom';
    busyItem.name = vscode.l10n.t('Octavo preview');
    busyItem.text = `$(sync~spin) ${vscode.l10n.t('Typesetting…')}`;

    const keys = new Map<string, boolean>();
    const setKey = (key: string, value: boolean): void => {
        if (keys.get(key) !== value) {
            keys.set(key, value);
            void vscode.commands.executeCommand('setContext', key, value);
        }
    };
    let busyTimer: NodeJS.Timeout | undefined;
    const show = (): void => {
        const v = PdfPanel.active;
        const s = v?.state;
        setKey('octavo.pdf.hasOutline', !!s?.outline.length);
        setKey('octavo.pdf.canGoBack', !!s?.back);
        setKey('octavo.pdf.canGoForward', !!s?.forward);
        setKey('octavo.pdf.followable', v?.following !== undefined);
        setKey('octavo.pdf.following', !!v?.following);
        if (!v || !s || !s.pageCount) {
            pageItem.hide();
            zoomItem.hide();
        } else {
            const label = s.labels?.[s.page - 1];
            pageItem.text = vscode.l10n.t('Page {0} of {1}',
                label && label !== String(s.page) ? `${label} (${s.page})` : s.page, s.pageCount);
            zoomItem.text = s.fit === 'auto' ? `${vscode.l10n.t('Automatic')} ${s.zoom}%`
                : s.fit === 'width' ? `${vscode.l10n.t('Fit Width')} ${s.zoom}%`
                : s.fit === 'page' ? `${vscode.l10n.t('Fit Page')} ${s.zoom}%` : `${s.zoom}%`;
            pageItem.show();
            zoomItem.show();
        }
        if (!PdfPanel.busyPanels.size) {
            clearTimeout(busyTimer);
            busyTimer = undefined;
            busyItem.hide();
        } else if (!busyTimer) {
            busyTimer = setTimeout(() => {
                if (PdfPanel.busyPanels.size) {
                    busyItem.show();
                }
            }, BUSY_AFTER_MS);
        }
    };

    const on = (f: (v: PdfPanel) => unknown) => () => {
        const v = PdfPanel.active;
        if (v) {
            void f(v);
        }
    };
    const toggle = on((v) => v.toggleFollow());
    show();
    return vscode.Disposable.from(
        pageItem, zoomItem, busyItem,
        { dispose: () => clearTimeout(busyTimer) },
        PdfPanel.onChanged(show),
        vscode.commands.registerCommand('octavo.pdf.goToPage', on(goToPage)),
        vscode.commands.registerCommand('octavo.pdf.goToSection', on(goToSection)),
        vscode.commands.registerCommand('octavo.pdf.selectZoom', on(selectZoom)),
        vscode.commands.registerCommand('octavo.pdf.thumbnails', on((v) => v.send({ type: 'thumbnails' }))),
        vscode.commands.registerCommand('octavo.pdf.back', on((v) => v.send({ type: 'history', go: 'back' }))),
        vscode.commands.registerCommand('octavo.pdf.forward', on((v) => v.send({ type: 'history', go: 'forward' }))),
        vscode.commands.registerCommand('octavo.pdf.zoomIn', on((v) => v.send({ type: 'zoom', value: 'in' }))),
        vscode.commands.registerCommand('octavo.pdf.zoomOut', on((v) => v.send({ type: 'zoom', value: 'out' }))),
        // one button that cycles: automatic -> fit width -> whole page -> automatic
        vscode.commands.registerCommand('octavo.pdf.fitWidth', on((v) => v.send({ type: 'zoom', value: 'cycle' }))),
        // two commands for one button, so the title bar shows whether it is on
        vscode.commands.registerCommand('octavo.pdf.follow', toggle),
        vscode.commands.registerCommand('octavo.pdf.unfollow', toggle));
}

function isPage(v: PdfPanel, text: string): boolean {
    const n = Number(text);
    return !!v.state.labels?.includes(text) || (Number.isInteger(n) && n >= 1 && n <= v.state.pageCount);
}

async function goToPage(v: PdfPanel): Promise<void> {
    const s = v.state;
    if (!s.pageCount) {
        return;
    }
    const page = await vscode.window.showInputBox({
        prompt: vscode.l10n.t('Type a page number between 1 and {0}, or a page label', s.pageCount),
        value: s.labels?.[s.page - 1] || String(s.page),
        validateInput: (t) => isPage(v, t.trim()) ? undefined : vscode.l10n.t('This document has no page {0}.', t),
    });
    if (page) {
        v.send({ type: 'goToPage', page: page.trim() });
    }
}

async function goToSection(v: PdfPanel): Promise<void> {
    const s = v.state;
    if (!s.outline.length) {
        void vscode.window.showInformationMessage(vscode.l10n.t('This PDF has no bookmarks.'));
        return;
    }
    const pick = await vscode.window.showQuickPick(s.outline.map((it, index) => ({
        label: ' '.repeat(it.level * 4) + it.title,
        description: it.page ? vscode.l10n.t('Page {0}', s.labels?.[it.page - 1] || it.page) : undefined,
        index,
    })), { placeHolder: vscode.l10n.t('Go to a section of the document'), matchOnDescription: true });
    if (pick) {
        v.send({ type: 'goToOutline', index: pick.index });
    }
}

async function selectZoom(v: PdfPanel): Promise<void> {
    const pick = await vscode.window.showQuickPick([
        { label: vscode.l10n.t('Automatic'), value: 'auto' },
        { label: vscode.l10n.t('Fit Width'), value: 'width' },
        { label: vscode.l10n.t('Fit Page'), value: 'page' },
        ...[0.5, 0.75, 1, 1.25, 1.5, 2, 3, 4].map((z) => ({ label: `${z * 100}%`, value: String(z) })),
    ], { placeHolder: vscode.l10n.t('Select Zoom Level') });
    if (pick) {
        v.send({ type: 'zoom', value: pick.value });
    }
}
