<form wire:submit="submit">
    <div>
        <label for="name">Name</label>
        <input type="text" id="name" wire:model="name">
        @error('name')<span class="error" wire:key="name-error">{{ $message }}</span>@enderror
    </div>
    <div>
        <label for="email">Email</label>
        <input type="email" id="email" wire:model="email">
        @error('email')<span class="error" wire:key="email-error">{{ $message }}</span>@enderror
    </div>
    <div>
        <label for="message">Message</label>
        <textarea id="message" wire:model="message"></textarea>
        @error('message')<span class="error" wire:key="message-error">{{ $message }}</span>@enderror
    </div>
    <button type="submit">Send</button>
    @if ($sent)<p wire:key="sent">Thanks, we will be in touch.</p>@endif
</form>
