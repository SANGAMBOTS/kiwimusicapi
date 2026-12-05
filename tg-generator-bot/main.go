package main

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"log"
	"net/http"
	"os"
	"strconv"
	"strings"
	"time"

	"go.mongodb.org/mongo-driver/bson"
	"go.mongodb.org/mongo-driver/mongo"
	"go.mongodb.org/mongo-driver/mongo/options"
)

const DefaultQuota int64 = 9999999999

type Config struct {
	BotToken   string
	BackendURL string
	MongoURI   string
	MongoDB    string
	OwnerID    int64
}

type APIKeyDoc struct {
	APIKey         string    `bson:"api_key"`
	TelegramUserID int64     `bson:"telegram_user_id"`
	Username       string    `bson:"username"`
	QuotaLimit     int64     `bson:"quota_limit"`
	Used           int64     `bson:"used"`
	Active         bool      `bson:"active"`
	CreatedAt      time.Time `bson:"created_at"`
	RevokedAt      *time.Time `bson:"revoked_at,omitempty"`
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
		backend = "https://kiwiapi.up.railway.app"
	}
	mongoURI := firstEnv("MONGO_URI", "MONGODB_URI", "DATABASE_URL")
	if mongoURI == "" {
		log.Fatal("MONGO_URI / MONGODB_URI is required")
	}
	mongoDB := firstEnv("MONGO_DB", "MONGODB_DB")
	if mongoDB == "" {
		mongoDB = "kiwi_music"
	}
	ownerID, _ := strconv.ParseInt(firstEnv("OWNER_ID", "ADMIN_ID"), 10, 64)
	return Config{
		BotToken:   token,
		BackendURL: strings.TrimRight(backend, "/"),
		MongoURI:   mongoURI,
		MongoDB:    mongoDB,
		OwnerID:    ownerID,
	}
}

func generateRandomKey() string {
	b := make([]byte, 24)
	_, _ = rand.Read(b)
	return "kiwi_" + hex.EncodeToString(b)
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

func revokeAndBackKeyboard() InlineKeyboardMarkup {
	return InlineKeyboardMarkup{
		InlineKeyboard: [][]InlineButton{
			{
				{Text: "🗑 Revoke Old API Key", CallbackData: "revoke_key"},
			},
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
		"• *1 active API key* per user\n" +
		"• *9,999,999,999* requests per API key\n" +
		"• To generate a new key, revoke your old key first\n\n" +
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

func getActiveKey(ctx context.Context, col *mongo.Collection, userID int64) (*APIKeyDoc, error) {
	var doc APIKeyDoc
	err := col.FindOne(ctx, bson.M{"telegram_user_id": userID, "active": true}).Decode(&doc)
	if err == mongo.ErrNoDocuments {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	return &doc, nil
}

func handleSpeed(client *http.Client, cfg Config, chatID int64) {
	// 1. Measure /health latency
	healthStart := time.Now()
	resp, err := client.Get(cfg.BackendURL + "/health")
	healthLatency := time.Since(healthStart)

	healthStatus := "🔴 Offline"
	httpCode := 0
	if err == nil {
		httpCode = resp.StatusCode
		_, _ = io.Copy(io.Discard, resp.Body)
		resp.Body.Close()
		if httpCode >= 200 && httpCode < 300 {
			healthStatus = "🟢 Operational"
		} else {
			healthStatus = fmt.Sprintf("🟡 Degraded (HTTP %d)", httpCode)
		}
	}

	// 2. Measure stream / download throughput
	streamStart := time.Now()
	streamResp, streamErr := client.Get(cfg.BackendURL + "/health")
	var bytesRead int64
	if streamErr == nil {
		bytesRead, _ = io.Copy(io.Discard, streamResp.Body)
		streamResp.Body.Close()
	}
	streamDur := time.Since(streamStart)
	mbps := 0.0
	if streamDur.Seconds() > 0 && bytesRead > 0 {
		mbps = (float64(bytesRead) * 8.0) / (streamDur.Seconds() * 1_000_000.0)
	}

	msg := fmt.Sprintf(
		"⚡ *Kiwi Music API Speed & Health*\n\n"+
			"• *Backend:* `%s`\n"+
			"• *Health:* %s (HTTP `%d`)\n"+
			"• *Ping Latency:* `%d ms`\n"+
			"• *Stream Response:* `%d ms` (`%.3f Mbps`)",
		cfg.BackendURL, healthStatus, httpCode,
		healthLatency.Milliseconds(),
		streamDur.Milliseconds(), mbps,
	)
	sendMessage(client, cfg.BotToken, chatID, msg, nil)
}

func handleCallback(client *http.Client, cfg Config, col *mongo.Collection, cb *CallbackQuery) {
	answerCallback(client, cfg.BotToken, cb.ID)
	if cb.Message == nil {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()

	chatID := cb.Message.Chat.ID
	msgID := cb.Message.MessageID
	back := backKeyboard()
	revBack := revokeAndBackKeyboard()
	menu := mainMenuKeyboard()

	switch cb.Data {
	case "back_menu":
		editMessage(client, cfg.BotToken, chatID, msgID, welcomeText(), &menu)

	case "gen_key":
		existing, err := getActiveKey(ctx, col, cb.From.ID)
		if err != nil {
			editMessage(client, cfg.BotToken, chatID, msgID, fmt.Sprintf("❌ Database error: `%v`", err), &back)
			return
		}
		if existing != nil {
			editMessage(client, cfg.BotToken, chatID, msgID,
				"⚠️ *You already have an active API key!*\n\n"+
					"Only *1 active key* is allowed per user.\n"+
					"Revoke your old key first to generate a new one.\n\n"+
					fmt.Sprintf("Current Key: `%s`", existing.APIKey), &revBack)
			return
		}

		doc := APIKeyDoc{
			APIKey:         generateRandomKey(),
			TelegramUserID: cb.From.ID,
			Username:       cb.From.Username,
			QuotaLimit:     DefaultQuota,
			Used:           0,
			Active:         true,
			CreatedAt:      time.Now().UTC(),
		}
		if _, err := col.InsertOne(ctx, doc); err != nil {
			editMessage(client, cfg.BotToken, chatID, msgID, fmt.Sprintf("❌ Failed to save key: `%v`", err), &back)
			return
		}
		editMessage(client, cfg.BotToken, chatID, msgID,
			fmt.Sprintf("🔑 *Your New API Key:*\n`%s`\n\n• Quota: *9,999,999,999* requests\n• Limit: *1 active key* per user", doc.APIKey), &revBack)

	case "my_keys":
		existing, err := getActiveKey(ctx, col, cb.From.ID)
		if err != nil {
			editMessage(client, cfg.BotToken, chatID, msgID, fmt.Sprintf("❌ Database error: `%v`", err), &back)
			return
		}
		if existing == nil {
			editMessage(client, cfg.BotToken, chatID, msgID,
				"📋 *My API Keys*\n\nYou have no active API key. Click *Generate API Key* from the menu.", &back)
			return
		}
		editMessage(client, cfg.BotToken, chatID, msgID,
			fmt.Sprintf("📋 *Active API Key:*\n`%s`\n\n• Created: `%s`\n• Quota: `%d / %d`",
				existing.APIKey, existing.CreatedAt.Format("2006-01-02 15:04 UTC"), existing.Used, existing.QuotaLimit), &revBack)

	case "revoke_key":
		now := time.Now().UTC()
		res, err := col.UpdateMany(ctx,
			bson.M{"telegram_user_id": cb.From.ID, "active": true},
			bson.M{"$set": bson.M{"active": false, "revoked_at": now}},
		)
		if err != nil {
			editMessage(client, cfg.BotToken, chatID, msgID, fmt.Sprintf("❌ Revoke failed: `%v`", err), &back)
			return
		}
		if res.ModifiedCount == 0 {
			editMessage(client, cfg.BotToken, chatID, msgID, "ℹ️ No active API key found to revoke.", &back)
			return
		}
		editMessage(client, cfg.BotToken, chatID, msgID,
			"🗑 *Old API Key Revoked!*\n\nYou can now generate a new API key from the menu.", &back)

	case "api_usage":
		existing, err := getActiveKey(ctx, col, cb.From.ID)
		if err != nil {
			editMessage(client, cfg.BotToken, chatID, msgID, fmt.Sprintf("❌ Database error: `%v`", err), &back)
			return
		}
		if existing == nil {
			editMessage(client, cfg.BotToken, chatID, msgID, "📊 *API Usage*\n\nNo active API key.", &back)
			return
		}
		remaining := existing.QuotaLimit - existing.Used
		editMessage(client, cfg.BotToken, chatID, msgID,
			fmt.Sprintf("📊 *API Usage:*\n\n• Key: `%s`\n• Used: `%d`\n• Remaining: `%d`\n• Limit: `%d`",
				existing.APIKey, existing.Used, remaining, existing.QuotaLimit), &back)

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
		resp, err := client.Get(cfg.BackendURL + "/health")
		if err != nil || resp.StatusCode >= 300 {
			if resp != nil {
				resp.Body.Close()
			}
			editMessage(client, cfg.BotToken, chatID, msgID,
				fmt.Sprintf("🔴 *API Status: Offline / Degraded*\nBackend: `%s`\nError: `%v`", cfg.BackendURL, err), &back)
			return
		}
		resp.Body.Close()
		editMessage(client, cfg.BotToken, chatID, msgID,
			fmt.Sprintf("🟢 *API Status: Operational*\nBackend: `%s`\nHTTP: `%d OK`", cfg.BackendURL, resp.StatusCode), &back)
	}
}

func main() {
	cfg := loadConfig()

	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	mongoClient, err := mongo.Connect(ctx, options.Client().ApplyURI(cfg.MongoURI))
	if err != nil {
		log.Fatalf("MongoDB connect error: %v", err)
	}
	if err := mongoClient.Ping(ctx, nil); err != nil {
		log.Fatalf("MongoDB ping error: %v", err)
	}
	col := mongoClient.Database(cfg.MongoDB).Collection("api_keys")
	log.Printf("Connected to MongoDB (%s.api_keys)", cfg.MongoDB)

	// Start lightweight HTTP healthcheck server for Railway
	go func() {
		port := firstEnv("PORT")
		if port == "" {
			port = "8080"
		}
		mux := http.NewServeMux()
		mux.HandleFunc("/health", func(w http.ResponseWriter, r *http.Request) {
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write([]byte(`{"status":"ok","service":"kiwi-tg-bot"}`))
		})
		mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
			w.WriteHeader(http.StatusOK)
			_, _ = w.Write([]byte("ok"))
		})
		log.Printf("Healthcheck server listening on :%s", port)
		if err := http.ListenAndServe(":"+port, mux); err != nil {
			log.Printf("Healthcheck server error: %v", err)
		}
	}()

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
				handleCallback(client, cfg, col, u.CallbackQuery)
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
			} else if strings.HasPrefix(text, "/speed") {
				handleSpeed(client, cfg, chatID)
			}
		}
	}
}
