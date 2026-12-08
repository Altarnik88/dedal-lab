let journalOnOpen = false;

export function openJournalOnNextVisit(): void {
  journalOnOpen = true;
}

export function takeJournalOnOpen(): boolean {
  const value = journalOnOpen;
  journalOnOpen = false;
  return value;
}
