// Alpine component of the sign-in fields of the MCP server OAuth credential form
// (`x-data="mcpSubFields"` on `#mcp-sub-fields`, see `sub_fields` in
// `src/config_pages/credentials/mcp_oauth.rs`).
//
// The fields (authorization server, client ID, client authentication) belong under whichever
// client choice shows them: the element moves into the form's `[data-client-slot="<client>"]`
// (`registered` or `client_credentials`) when the parent's `client` changes. `register` has no
// slot and shows none.
document.addEventListener('alpine:init', () => {
  Alpine.data('mcpSubFields', () => ({
    init(): void {
      const move = (): void => {
        const client = (this as unknown as { client: string }).client;
        const slot = this.$el
          .closest('form')
          ?.querySelector(`[data-client-slot="${client}"]`);
        if (slot && this.$el.parentNode !== slot) {
          slot.appendChild(this.$el);
        }
      };
      move();
      this.$watch('client', move);
    },
  }));
});
