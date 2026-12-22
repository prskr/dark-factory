// Alpine component of the delete confirmation (`x-data="deleteDialog({ exportUrl, filename })"`
// on the card inside the dialog).
//
// State: `exporting` while "Export first" downloads the archive (the Delete button is disabled
// then), `failed` when the export ended with an error (the hint says so and "Export first" is
// offered again). The dialog stays open the whole time; Delete is enabled again when the
// download completed or failed, so the board member can still delete without an archive.
interface DeleteDialogArgs {
  exportUrl: string;
  filename: string;
}

document.addEventListener('alpine:init', () => {
  Alpine.data('deleteDialog', (args: DeleteDialogArgs) => ({
    exporting: false,
    failed: false,
    async exportFirst(): Promise<void> {
      this.exporting = true
      this.failed = false
      try {
        const response = await fetch(args.exportUrl)
        if (!response.ok) throw new Error(`export failed: ${response.status}`)
        const blob = await response.blob()
        const url = URL.createObjectURL(blob)
        const link = document.createElement('a')
        link.href = url
        link.download = args.filename
        link.click()
        URL.revokeObjectURL(url)
      } catch (error) {
        console.warn('export first failed', error)
        this.failed = true
      } finally {
        this.exporting = false
      }
    },
  }))
})
