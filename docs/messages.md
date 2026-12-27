# Slack, email and webhooks

Set these up under **Settings**, then press **Send a test**.

## Slack

1. On [api.slack.com/apps](https://api.slack.com/apps), make an app **from a manifest** with this:

   ```yaml
   display_information:
     name: pintu
   features:
     bot_user:
       display_name: pintu
     slash_commands:
       - command: /pintu
         description: Ask for access
         usage_hint: request orders-db read 2h why you need it
   oauth_config:
     scopes:
       bot: [chat:write, im:write, users:read, users:read.email, commands]
   settings:
     socket_mode_enabled: true
   ```

2. Install it, and copy the **Bot User OAuth Token** (`xoxb-…`) into pintu.
3. Under **Basic Information → App-Level Tokens**, make a token with the scope `connections:write`, and copy it
   (`xapp-…`) into pintu as the **App token**.
4. For news in a channel, invite the bot there and name the channel in pintu.
5. If you like, give it a face: upload [pintu-icon.png](../brand/pintu-icon.png) under **Basic Information → Display Information**.

pintu finds people by their email address, so it must be the same in both.

With the app token, pintu calls Slack and keeps the line open, so **pintu can stay on your private network**. It only has to
reach `slack.com` itself. If pintu is on the internet anyway, you can leave the app token out: turn Socket Mode off, set the
address of the command to `https://pintu.example.com/api/slack/command`, and copy the **Signing Secret** into pintu.

```
/pintu list
/pintu request orders-db read 2h checkout is slow
/pintu code 42 12345678
```

You ask in Slack, but approve in pintu, where a code from your phone proves that it is you. Guests from other companies
can't use it.

## Email

Any mail server with SMTP. pintu sends requests, codes, decisions and invitations. It doesn't read mail: anyone can write
any sender into an email, so a request by email would prove nothing.

The mail to an approver has everything to decide: who asks for what, for how long and why, and the code in large. The
link in it is only an extra for whoever can reach pintu. Pictures are inside the mail, so nothing is loaded from your
network. The subject and the preview never show the code, because a locked phone does. The name of your pintu from the
settings is the name of the sender.

Codes to sign in or to connect never go by email. They come from the authenticator app of each person.

## Webhook

pintu posts `{"text", "link", "at"}` for requests, decisions and access. To check that it comes from pintu, compare the
header `X-Pintu-Signature` with the HMAC-SHA256 of `at + "." + body`, in hex, with your secret. `at` is in `X-Pintu-Time`.
