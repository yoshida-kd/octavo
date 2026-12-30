/**
 * The setting `octavo.previewAutoSave`: a manuscript whose preview is open is saved half a second after the last
 * keystroke, so that the PDF follows the writing. Off by default; only the manuscripts the preview shows.
 *
 * VS Code's own `files.autoSave` does this for every file, or for every Markdown file. Here nothing is saved that the
 * preview does not show, and what is expensive (the session handouts) waits longer after such a save (handouts.ts).
 */
import * as vscode from 'vscode';

const WAIT = 500;
/** Every key: the pages in view at once, if only words changed (`quick`). The whole PDF, made from the editor's text, waits for
 *  this pause (it would keep the next key waiting); not if something else changed. The save comes after: over Remote-SSH it takes 0.1 s and more by itself. */
const DRAFT = 400;

/** The last time each file was saved from here (path -> time). */
const saved = new Map<string, number>();

/** Was this save made from here, not by the user? */
export function autoSaved(doc: vscode.TextDocument): boolean {
    return Date.now() - (saved.get(doc.uri.toString()) ?? 0) < 3000;
}

/** The button in the editor's title bar: where the setting was made, or for the user. */
export async function setAutoSave(on: boolean): Promise<void> {
    const cfg = vscode.workspace.getConfiguration('octavo', vscode.window.activeTextEditor?.document.uri);
    const at = cfg.inspect<boolean>('previewAutoSave');
    await cfg.update('previewAutoSave', on, at?.workspaceFolderValue !== undefined ? vscode.ConfigurationTarget.WorkspaceFolder
        : at?.workspaceValue !== undefined ? vscode.ConfigurationTarget.Workspace : vscode.ConfigurationTarget.Global);
}

export class AutoSave implements vscode.Disposable {
    private readonly timers = new Map<string, NodeJS.Timeout[]>();
    /** A save that failed (the file changed on disk, is read-only …): not tried again until the user saved. */
    private readonly given = new Set<string>();
    private readonly subs: vscode.Disposable[] = [];
    /** What `quick` is working on, and what was typed meanwhile (the last of it). */
    private asking = false;
    private next?: vscode.TextDocument;

    constructor(private readonly shows: (doc: vscode.TextDocument) => boolean,
                private readonly draft: (doc: vscode.TextDocument, early?: boolean) => void,
                private readonly quick: (doc: vscode.TextDocument) => Promise<boolean>,
                private readonly log: (s: string) => void) {
        this.subs.push(
            vscode.workspace.onDidChangeTextDocument((e) => {
                if (e.contentChanges.length) {
                    this.changed(e.document);
                }
            }),
            // turned on in the middle of writing: what is not saved yet goes first
            vscode.workspace.onDidChangeConfiguration((e) => {
                if (e.affectsConfiguration('octavo.previewAutoSave')) {
                    vscode.workspace.textDocuments.filter((d) => d.isDirty).forEach((d) => this.changed(d));
                }
            }),
            vscode.workspace.onDidSaveTextDocument((d) => this.given.delete(d.uri.toString())),
            vscode.workspace.onDidCloseTextDocument((d) => {
                this.stop(d);
                this.given.delete(d.uri.toString());
            }),
        );
    }

    dispose(): void {
        this.timers.forEach((ts) => ts.forEach((t) => clearTimeout(t)));
        this.subs.forEach((s) => s.dispose());
    }

    private stop(doc: vscode.TextDocument): void {
        const key = doc.uri.toString();
        this.timers.get(key)?.forEach((t) => clearTimeout(t));
        this.timers.delete(key);
    }

    private changed(doc: vscode.TextDocument): void {
        this.stop(doc);
        const key = doc.uri.toString();
        // not isDirty: the first change after a save can arrive before the file is marked as changed (save() looks)
        if (doc.isUntitled || this.given.has(key)
            || !vscode.workspace.getConfiguration('octavo', doc.uri).get<boolean>('previewAutoSave', false)
            || !this.shows(doc)) {
            return;
        }
        void this.quickly(doc);
        this.timers.set(key, [setTimeout(() => this.draft(doc), DRAFT), setTimeout(() => void this.save(doc), WAIT)]);
    }

    private async quickly(doc: vscode.TextDocument): Promise<void> {
        this.next = doc;
        if (this.asking) {
            return;
        }
        this.asking = true;
        try {
            while (this.next) {
                const now = this.next;
                this.next = undefined;
                if (!await this.quick(now) && !this.next && !now.isClosed) {
                    this.draft(now, true);
                }
            }
        } finally {
            this.asking = false;
        }
    }

    private async save(doc: vscode.TextDocument): Promise<void> {
        const key = doc.uri.toString();
        this.timers.delete(key);
        if (doc.isClosed || !doc.isDirty) {
            return;
        }
        const version = doc.version;
        saved.set(key, Date.now());
        // Not doc.save(): that formats and trims the file as a save by hand does, under the cursor of someone in the
        // middle of a line, or of a word the Japanese input has not settled yet
        if (vscode.window.activeTextEditor?.document === doc) {
            await vscode.commands.executeCommand('workbench.action.files.saveWithoutFormatting');
        } else {
            await doc.save();
        }
        if (doc.isDirty && doc.version === version) {
            this.given.add(key);
            this.log(`[preview] ${vscode.workspace.asRelativePath(doc.uri)} could not be saved by itself; save it by hand`);
        }
    }
}
