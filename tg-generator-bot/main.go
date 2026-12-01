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
}

type Update struct {
	UpdateID int64    `json:"update_id"`
	Message  *Message `json:"message,omitempty"`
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
	return Config{
		BotToken:       token,
		BackendURL:     strings.TrimRight(backend, "/"),
		InternalSecret: firstEnv("INTERNAL_API_SECRET", "INTERNAL_SECRET"),
	}
}

func sendMessage(client *http.Client, token string, chatID int64, text string) {
	url := fmt.Sprintf("https://api.telegram.org/bot%s/sendMessage", token)
	payload, _ := json.Marshal(map[string]any{
		"chat_id":    chatID,
		"text":       text,
		"parse_mode": "Markdown",
	})
	resp, err := client.Post(url, "application/json", bytes.NewReader(payload))
	if err != nil {
		log.Printf("sendMessage error: %v", err)
		return
	}
	resp.Body.Close()
}

func generateAPIKey(client *http.Client, cfg Config, userID int64, username string) (string, error) {
	url := fmt.Sprintf("%s/internal/api-keys/generate", cfg.BackendURL)
	payload, _ := json.Marshal(map[string]any{
		"telegram_user_id": userID,
		"username":         username,
	})
	req, err := http.NewRequest(http.MethodPost, url, bytes.NewReader(payload))
	if err != nil {
		return "", err
	}
	req.Header.Set("Content-Type", "application/json")
	if cfg.InternalSecret != "" {
		req.Header.Set("X-Internal-Secret", cfg.InternalSecret)
	}
	resp, err := client.Do(req)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	body, _ := io.ReadAll(resp.Body)
	if resp.StatusCode >= 300 {
		return "", fmt.Errorf("backend returned %d: %s", resp.StatusCode, string(body))
	}
	var res map[string]any
	if err := json.Unmarshal(body, &res); err != nil {
		return "", err
	}
	if key, ok := res["api_key"].(string); ok {
		return key, nil
	}
	return string(body), nil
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
			if u.Message == nil || u.Message.Text == "" {
				continue
			}

			text := strings.TrimSpace(u.Message.Text)
			chatID := u.Message.Chat.ID

			switch {
			case strings.HasPrefix(text, "/start"):
				sendMessage(client, cfg.BotToken, chatID,
					"🥝 *Kiwi Music API (Rust + Go + C++)*\n\nUse `/key` to generate your API key.")
			case strings.HasPrefix(text, "/key"):
				var uid int64
				var uname string
				if u.Message.From != nil {
					uid = u.Message.From.ID
					uname = u.Message.From.Username
				}
				key, err := generateAPIKey(client, cfg, uid, uname)
				if err != nil {
					sendMessage(client, cfg.BotToken, chatID, fmt.Sprintf("❌ Failed to generate key: `%v`", err))
				} else {
					sendMessage(client, cfg.BotToken, chatID, fmt.Sprintf("✅ Your API Key:\n`%s`", key))
				}
			}
		}
	}
}
