package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"log"
	"net/http"
	"os"
	"strconv"
	"strings"
	"time"
)

type Config struct {
	BotToken       string
	BackendURL     string
	InternalSecret string
	OwnerID        int64
}

type Update struct {
	UpdateID      int64          `json:"update_id"`
	Message       *Message       `json:"message,omitempty"`
	CallbackQuery *CallbackQuery `json:"callback_query,omitempty"`
}

type CallbackQuery struct {
	ID      string   `json:"id"`
	From    User     `json:"from"`
	Message *Message `json:"message,omitempty"`
	Data    string   `json:"data"`
}

type Message struct {
	MessageID int64  `json:"message_id"`
	Chat      Chat   `json:"chat"`
	From      *User  `json:"from,omitempty"`
	Text      string `json:"text"`
}

type Chat struct {
	ID int64 `json:"id"`
}

type User struct {
	ID        int64  `json:"id"`
	Username  string `json:"username"`
	FirstName string `json:"first_name"`
}

type GetUpdatesResponse struct {
	OK     bool     `json:"ok"`
	Result []Update `json:"result"`
}

type InlineButton struct {
	Text         string `json:"text"`
	CallbackData string `json:"callback_data"`
}

type InlineKeyboardMarkup struct {
	InlineKeyboard [][]InlineButton `json:"inline_keyboard"`
}

func firstEnv(keys ...string) string {
	for _, k := range keys {
		if v := strings.TrimSpace(os.Getenv(k)); v != "" {
			return v
		}
	}
	return ""
}

func loadConfig() Config {
	token := firstEnv("TELEGRAM_BOT_TOKEN", "BOT_TOKEN", "TG_BOT_TOKEN")
	if token == "" {
		log.Fatal("BOT_TOKEN / TELEGRAM_BOT_TOKEN is required")
	}
	backend := firstEnv("BACKEND_URL", "API_BASE_URL", "BACKEND_BASE_URL")
	if backend == "" {
		backend = "http://localhost:8088"
	}
	ownerID, _ := strconv.ParseInt(firstEnv("OWNER_ID", "ADMIN_ID"), 10, 64)
	return Config{
		BotToken:       token,
		BackendURL:     strings.TrimRight(backend, "/"),
		InternalSecret: firstEnv("INTERNAL_API_SECRET", "INTERNAL_SECRET"),
		OwnerID:        ownerID,
	}
}

func mainMenuKeyboard() InlineKeyboardMarkup {
	return InlineKeyboardMarkup{
		InlineKeyboard: [][]InlineButton{
			{
				{Text: "🔑 Generate API Key", CallbackData: "gen_key"},
				{Text: "📋 My API Keys", CallbackData: "my_keys"},
			},
			{
				{Text: "📊 API Usage", CallbackData: "api_usage"},
				{Text: "📖 Documentation", CallbackData: "docs"},
			},
			{
				{Text: "🟢 API Status", CallbackData: "api_status"},
			},
		},
	}
}

func backKeyboard() InlineKeyboardMarkup {
	return InlineKeyboardMarkup{
		InlineKeyboard: [][]InlineButton{
			{
				{Text: "🔙 Back to Menu", CallbackData: "back_menu"},
			},
		},
	}
}

func welcomeText() string {
	return "✨ *Welcome to Kiwi Music API Key Manager!*\n\n" +
		"*Kiwi Music API* is a centralized, high-speed music infrastructure service providing:\n" +
		"• 🔍 Fast music search & metadata\n" +
		"• ⚡ Yukisbox audio caching (upload once, reuse forever)\n" +
		"• 🎧 High-speed streaming & direct download links\n" +
		"• 🤖 Multi-bot & client support (Rust, Go & C++)\n\n" +
		"*API Key Policy:*\n" +
		"Each API key receives *200 lifetime successful requests*.\n" +
		"Failed requests do _not_ consume quota.\n\n" +
		"Select an option below to get started:"
}

func tgPost(client *http.Client, token, method string, payload map[string]any) {
	url := fmt.Sprintf("https://api.telegram.org/bot%s/%s", token, method)
	b, _ := json.Marshal(payload)
	resp, err := client.Post(url, "application/json", bytes.NewReader(b))
	if err != nil {
		log.Printf("%s error: %v", method, err)
		return
	}
	resp.Body.Close()
}

func sendMessage(client *http.Client, token string, chatID int64, text string, kb *InlineKeyboardMarkup) {
	payload := map[string]any{
		"chat_id":    chatID,
		"text":       text,
		"parse_mode": "Markdown",
	}
	if kb != nil {
		payload["reply_markup"] = kb
	}
	tgPost(client, token, "sendMessage", payload)
}

func editMessage(client *http.Client, token string, chatID, msgID int64, text string, kb *InlineKeyboardMarkup) {
	payload := map[string]any{
		"chat_id":    chatID,
		"message_id": msgID,
		"text":       text,
		"parse_mode": "Markdown",
	}
	if kb != nil {
		payload["reply_markup"] = kb
	}
	tgPost(client, token, "editMessageText", payload)
}

func answerCallback(client *http.Client, token, cbID string) {
	tgPost(client, token, "answerCallbackQuery", map[string]any{
		"callback_query_id": cbID,
	})
}

func callBackend(client *http.Client, cfg Config, method, path string, body map[string]any) (int, []byte, error) {
	url := cfg.BackendURL + path
	var reader io.Reader
	if body != nil {
		b, _ := json.Marshal(body)
		reader = bytes.NewReader(b)
	}
	req, err := http.NewRequest(method, url, reader)
	if err != nil {
		return 0, nil, err
	}
	req.Header.Set("Content-Type", "application/json")
	if cfg.InternalSecret != "" {
		req.Header.Set("X-Internal-Secret", cfg.InternalSecret)
	}
	resp, err := client.Do(req)
	if err != nil {
		return 0, nil, err
	}
	defer resp.Body.Close()
	data, _ := io.ReadAll(resp.Body)
	return resp.StatusCode, data, nil
}

func handleCallback(client *http.Client, cfg Config, cb *CallbackQuery) {
	answerCallback(client, cfg.BotToken, cb.ID)
	if cb.Message == nil {
		return
	}
	chatID := cb.Message.Chat.ID
	msgID := cb.Message.MessageID
	back := backKeyboard()
	menu := mainMenuKeyboard()

	switch cb.Data {
	case "back_menu":
		editMessage(client, cfg.BotToken, chatID, msgID, welcomeText(), &menu)

	case "gen_key":
		status, data, err := callBackend(client, cfg, http.MethodPost, "/internal/api-keys/generate", map[string]any{
			"telegram_user_id": cb.From.ID,
			"username":         cb.From.Username,
		})
		if err != nil || status >= 300 {
			editMessage(client, cfg.BotToken, chatID, msgID,
				fmt.Sprintf("❌ *Failed to generate API key*\n`%v` (HTTP %d)", err, status), &back)
			return
		}
		var res map[string]any
		_ = json.Unmarshal(data, &res)
		if key, ok := res["api_key"].(string); ok {
			editMessage(client, cfg.BotToken, chatID, msgID,
				fmt.Sprintf("🔑 *Your API Key:*\n`%s`\n\nKeep it secret! Each key has *200 lifetime requests*.", key), &back)
		} else {
			editMessage(client, cfg.BotToken, chatID, msgID,
				fmt.Sprintf("🔑 *API Response:*\n```json\n%s\n```", string(data)), &back)
		}

	case "my_keys":
		status, data, err := callBackend(client, cfg, http.MethodGet, fmt.Sprintf("/internal/api-keys/user/%d", cb.From.ID), nil)
		if err != nil || status >= 300 {
			editMessage(client, cfg.BotToken, chatID, msgID,
				fmt.Sprintf("📋 *My API Keys*\nCould not fetch keys (HTTP %d).", status), &back)
			return
		}
		editMessage(client, cfg.BotToken, chatID, msgID,
			fmt.Sprintf("📋 *My API Keys:*\n```json\n%s\n```", string(data)), &back)

	case "api_usage":
		status, data, err := callBackend(client, cfg, http.MethodGet, fmt.Sprintf("/internal/api-keys/usage/%d", cb.From.ID), nil)
		if err != nil || status >= 300 {
			editMessage(client, cfg.BotToken, chatID, msgID,
				fmt.Sprintf("📊 *API Usage*\nCould not fetch usage (HTTP %d).", status), &back)
			return
		}
		editMessage(client, cfg.BotToken, chatID, msgID,
			fmt.Sprintf("📊 *API Usage:*\n```json\n%s\n```", string(data)), &back)

	case "docs":
		docsText := "📖 *Kiwi Music API Documentation*\n\n" +
			"*Base URL:* `" + cfg.BackendURL + "`\n" +
			"*Auth Header:* `X-API-Key: <your_key>`\n\n" +
			"*Endpoints:*\n" +
			"• `GET /health` — Service health\n" +
			"• `GET /v1/search?q=<query>` — Multi-provider search\n" +
			"• `GET /v1/resolve/{track_id}` — Resolve track & audio\n" +
			"• `GET /stream/{track_id}` — Stream audio"
		editMessage(client, cfg.BotToken, chatID, msgID, docsText, &back)

	case "api_status":
		status, _, err := callBackend(client, cfg, http.MethodGet, "/health", nil)
		if err != nil || status >= 300 {
			editMessage(client, cfg.BotToken, chatID, msgID,
				fmt.Sprintf("🔴 *API Status: Offline / Degraded*\nBackend: `%s`\nError: `%v`", cfg.BackendURL, err), &back)
			return
		}
		editMessage(client, cfg.BotToken, chatID, msgID,
			fmt.Sprintf("🟢 *API Status: Operational*\nBackend: `%s`\nHTTP: `%d OK`", cfg.BackendURL, status), &back)
	}
}

func main() {
	cfg := loadConfig()
	client := &http.Client{Timeout: 35 * time.Second}
	var offset int64 = 0

	log.Printf("Kiwi Go Telegram Bot started (backend: %s)", cfg.BackendURL)

	for {
		url := fmt.Sprintf("https://api.telegram.org/bot%s/getUpdates?timeout=25&offset=%s",
			cfg.BotToken, strconv.FormatInt(offset, 10))
		resp, err := client.Get(url)
		if err != nil {
			log.Printf("getUpdates error: %v", err)
			time.Sleep(3 * time.Second)
			continue
		}

		var updates GetUpdatesResponse
		if err := json.NewDecoder(resp.Body).Decode(&updates); err != nil {
			resp.Body.Close()
			log.Printf("decode updates error: %v", err)
			time.Sleep(2 * time.Second)
			continue
		}
		resp.Body.Close()

		for _, u := range updates.Result {
			if u.UpdateID >= offset {
				offset = u.UpdateID + 1
			}
			if u.CallbackQuery != nil {
				handleCallback(client, cfg, u.CallbackQuery)
				continue
			}
			if u.Message == nil || u.Message.Text == "" {
				continue
			}

			text := strings.TrimSpace(u.Message.Text)
			chatID := u.Message.Chat.ID
			menu := mainMenuKeyboard()

			if strings.HasPrefix(text, "/start") || strings.HasPrefix(text, "/menu") {
				sendMessage(client, cfg.BotToken, chatID, welcomeText(), &menu)
			}
		}
	}
}
