(function() {

	const BOT_SHAPES = [
		{
			"id": "byeol",
			"name": "별",
			"path": "M46 11A5 5 0 0 1 54 11Q63 37 89 46A5 5 0 0 1 89 54Q63 63 54 89A5 5 0 0 1 46 89Q37 63 11 54A5 5 0 0 1 11 46Q37 37 46 11Z",
			"eyes": {
				"x": 56,
				"y": 50,
				"spacing": 15,
				"scale": 1.1
			},
			"eye": {
				"w": 6.38,
				"h": 17.54
			},
			"box": {
				"x": 8.02,
				"y": 8.02,
				"size": 83.96
			}
		},
		{
			"id": "ghost",
			"name": "유령",
			"path": "M24 50C24 28 35 12 50 12C65 12 76 28 76 50L77 80C77 85 73 88 68 88C63 88 61 84 59 81C57 84 54 88 50 88C46 88 43 84 41 81C39 84 37 88 32 88C27 88 23 85 23 80Z",
			"eyes": {
				"x": 56,
				"y": 42,
				"spacing": 16,
				"scale": 1.15
			},
			"eye": {
				"w": 6.67,
				"h": 18.34
			},
			"box": {
				"x": 11,
				"y": 11,
				"size": 78
			}
		},
		{
			"id": "cat",
			"name": "고양이",
			"path": "M50 23C68 23 82 30 82 45C82 58 68 65 50 65C32 65 18 58 18 45C18 30 32 23 50 23ZM24 42C21 32 20 22 22 15C23 11 26 10 29 12C34 16 39 21 44 28L36 42ZM64 42L56 28C61 21 66 16 71 12C74 10 77 11 78 15C80 22 79 32 76 42ZM38 56L62 56C70 56 74 66 74 76C74 83 70 86 63 86L37 86C30 86 26 83 26 76C26 66 30 56 38 56ZM70 72C77 74 81 70 80 64C79 60 81 57 84 58C87 59 88.5 63 88 68C87 77 80 83 70 81Z",
			"eyes": {
				"x": 56,
				"y": 43,
				"spacing": 17,
				"scale": 1.1
			},
			"eye": {
				"w": 6.38,
				"h": 17.54
			},
			"box": {
				"x": 14.54,
				"y": 10,
				"size": 77
			}
		},
		{
			"id": "bunny",
			"name": "토끼",
			"path": "M50 28C66 28 76.5 36 76.5 48C76.5 60 66 66.5 50 66.5C34 66.5 23.5 60 23.5 48C23.5 36 34 28 50 28ZM44.03 30.7A7.4 7.4 0 1 1 29.78 34.62L25.25 14.4A6.4 6.4 0 0 1 37.58 11.01ZM70.09 35.11A7.4 7.4 0 1 1 56.14 30.23L64.07 10.6A6.4 6.4 0 0 1 76.13 14.83ZM31.5 76A18.5 15.5 0 1 1 68.5 76A18.5 15.5 0 1 1 31.5 76ZM30 88A9 4.8 0 1 1 48 88A9 4.8 0 1 1 30 88ZM52 88A9 4.8 0 1 1 70 88A9 4.8 0 1 1 52 88Z",
			"eyes": {
				"x": 56,
				"y": 47,
				"spacing": 16,
				"scale": 1.1
			},
			"eye": {
				"w": 6.38,
				"h": 17.54
			},
			"box": {
				"x": 5.89,
				"y": 5.58,
				"size": 88.22
			}
		},
		{
			"id": "cloud",
			"name": "구름",
			"path": "M24 76C14 76 9 69 9 61C9 52 15 46 23 45.5C25 33 36 24 49 24C61 24 70 31 73 41C83 41 91 49 91 59C91 69 83 76 74 76Z",
			"eyes": {
				"x": 56,
				"y": 54,
				"spacing": 17,
				"scale": 1.15
			},
			"eye": {
				"w": 6.67,
				"h": 18.34
			},
			"box": {
				"x": 8,
				"y": 8,
				"size": 84
			}
		},
		{
			"id": "chat",
			"name": "말풍선",
			"path": "M28 14L72 14C82 14 90 22 90 32L90 54C90 64 82 72 72 72L42 72L25 86C23.5 87.3 21.5 86 22.3 84L27 71.5C17 70 10 63 10 54L10 32C10 22 18 14 28 14Z",
			"eyes": {
				"x": 56,
				"y": 42,
				"spacing": 18,
				"scale": 1.25
			},
			"eye": {
				"w": 7.25,
				"h": 19.94
			},
			"box": {
				"x": 9,
				"y": 9.26,
				"size": 82
			}
		},
		{
			"id": "lightbulb",
			"name": "전구",
			"path": "M36 72L36 66C36 60 18 55 18 40A32 32 0 0 1 82 40C82 55 64 60 64 66L64 72ZM36 68L64 68L64 77A4 4 0 0 1 60 81L40 81A4 4 0 0 1 36 77ZM43 78L57 78L57 84A4 4 0 0 1 53 88L47 88A4 4 0 0 1 43 84Z",
			"eyes": {
				"x": 56,
				"y": 40,
				"spacing": 17,
				"scale": 1.2
			},
			"eye": {
				"w": 6.96,
				"h": 19.14
			},
			"box": {
				"x": 9.01,
				"y": 7.02,
				"size": 81.98
			}
		},
		{
			"id": "mug",
			"name": "머그잔",
			"path": "M22 20L62 20C67 20 70 23 70 28L70 72C70 80 64 86 56 86L28 86C20 86 14 80 14 72L14 28C14 23 17 20 22 20ZM68 36C80 34 87 42 87 53C87 64 80 72 68 70ZM69 45L69 61C75.5 62 79 58.5 79 53C79 47.5 76 44 69 45Z",
			"eyes": {
				"x": 48,
				"y": 49,
				"spacing": 16,
				"scale": 1.15
			},
			"eye": {
				"w": 6.67,
				"h": 18.34
			},
			"box": {
				"x": 13,
				"y": 15.5,
				"size": 75
			}
		},
		{
			"id": "sprout",
			"name": "새싹",
			"path": "M49.5 19L50.5 19A3 3 0 0 1 53.5 22L53.5 46L46.5 46L46.5 22A3 3 0 0 1 49.5 19ZM49 38C36 41 22.5 36 17.6 23.4A1.4 1.4 0 0 1 18.4 21.6C29 17.5 41.5 21.5 49 34ZM51 30C57 14.5 72 8.5 82.6 11.8A1.4 1.4 0 0 1 83.5 13.4C80.5 27.5 66 35.5 51 34ZM24 44L76 44A4 4 0 0 1 80 48L80 54A4 4 0 0 1 76 58L24 58A4 4 0 0 1 20 54L20 48A4 4 0 0 1 24 44ZM24 56L76 56L71 84C70.4 87.5 68 90 64.5 90L35.5 90C32 90 29.6 87.5 29 84Z",
			"eyes": {
				"x": 56,
				"y": 71,
				"spacing": 16,
				"scale": 1.05
			},
			"eye": {
				"w": 6.09,
				"h": 16.75
			},
			"box": {
				"x": 9.98,
				"y": 9.92,
				"size": 81.08
			}
		},
		{
			"id": "rocket",
			"name": "로켓",
			"path": "M46 10C48 8.5 52 8.5 54 10C64 17 71 29 71 44L71 72L29 72L29 44C29 29 36 17 46 10ZM29 56L71 56C80 61 86 70 86 80C86 84 83 86 79 85L72 83L28 83L21 85C17 86 14 84 14 80C14 70 20 61 29 56ZM42 80L58 80C59 86 55 90 50 92C45 90 41 86 42 80Z",
			"eyes": {
				"x": 56,
				"y": 46,
				"spacing": 15,
				"scale": 1.05
			},
			"eye": {
				"w": 6.09,
				"h": 16.75
			},
			"box": {
				"x": 7.44,
				"y": 7.88,
				"size": 85.13
			}
		},
		{
			"id": "book",
			"name": "책",
			"path": "M12 32C12 29 14 27 17 26C30 21.5 42 23 50 31C58 23 70 21.5 83 26C86 27 88 29 88 32L88 64L89 64C90.7 64 92 65.3 92 67L92 75C92 77 90.5 78 88.5 77.5C76 75 60 76 50 84C40 76 24 75 11.5 77.5C9.5 78 8 77 8 75L8 67C8 65.3 9.3 64 11 64L12 64Z",
			"eyes": {
				"x": 56,
				"y": 51,
				"spacing": 18,
				"scale": 1.1
			},
			"eye": {
				"w": 6.38,
				"h": 17.54
			},
			"box": {
				"x": 7,
				"y": 10.75,
				"size": 86
			}
		},
		{
			"id": "magnifier",
			"name": "돋보기",
			"path": "M41 12A29 29 0 0 1 64.44 58.08L68.5 62.13A8 8 0 0 1 75.65 64.33L87.67 76.36A8 8 0 0 1 76.36 87.67L64.33 75.65A8 8 0 0 1 62.13 68.5L58.08 64.44A29 29 0 1 1 41 12Z",
			"eyes": {
				"x": 47,
				"y": 40,
				"spacing": 17,
				"scale": 1.15
			},
			"eye": {
				"w": 6.67,
				"h": 18.34
			},
			"box": {
				"x": 11,
				"y": 11,
				"size": 79.86
			}
		},
		{
			"id": "shield",
			"name": "방패",
			"path": "M50 14C60 18 72 18 82 16Q86 16 86 20L86 46C86 64 72 78 54 86.5Q50 88.5 46 86.5C28 78 14 64 14 46L14 20Q14 16 18 16C28 18 40 18 50 14Z",
			"eyes": {
				"x": 56,
				"y": 42,
				"spacing": 17,
				"scale": 1.15
			},
			"eye": {
				"w": 6.67,
				"h": 18.34
			},
			"box": {
				"x": 12.25,
				"y": 13,
				"size": 75.5
			}
		},
		{
			"id": "toast",
			"name": "식빵",
			"path": "M18 42C11 40 8 33 10 26C12 17 22 12 33 13C40 11 60 11 67 13C78 12 88 17 90 26C92 33 89 40 82 42L82 80C82 86 78 90 72 90L28 90C22 90 18 86 18 80Z",
			"eyes": {
				"x": 56,
				"y": 56,
				"spacing": 19,
				"scale": 1.2
			},
			"eye": {
				"w": 6.96,
				"h": 19.14
			},
			"box": {
				"x": 8.4,
				"y": 9.15,
				"size": 83.21
			}
		},
		{
			"id": "controller",
			"name": "게임패드",
			"path": "M28 22C38 20 44 23 50 23C56 23 62 20 72 22C84 24 90 34 91 48C92 62 91 76 82 80C75 83 69 78 66 72C63 67 58 66 50 66C42 66 37 67 34 72C31 78 25 83 18 80C9 76 8 62 9 48C10 34 16 24 28 22Z",
			"eyes": {
				"x": 56,
				"y": 42,
				"spacing": 16,
				"scale": 1.05
			},
			"eye": {
				"w": 6.09,
				"h": 16.75
			},
			"box": {
				"x": 7.69,
				"y": 8.79,
				"size": 84.62
			}
		},
		{
			"id": "whale",
			"name": "고래",
			"path": "M21 62A35 25 0 1 1 91 62A35 25 0 1 1 21 62ZM23 62C17 54 17 46 19 40C14 41 9 38 9 33C9 29 13 27 17 29C19 30 20.5 32 21 34C22 31 24 28 28 27C32 26.5 35 30 34 34C33 38 30 40 27 41C27 46 29 50 33 54ZM62 40C59 34 53 32 52 27C51.5 23.5 54 21.5 57 22.5C61 24 63.5 31 64.5 40ZM63.5 40C64.5 31 67 24 71 22.5C74 21.5 76.5 23.5 76 27C75 32 69 34 66 40ZM35 85A9 5 0 1 1 53 85A9 5 0 1 1 35 85Z",
			"eyes": {
				"x": 64,
				"y": 60,
				"spacing": 17,
				"scale": 1.15
			},
			"eye": {
				"w": 6.67,
				"h": 18.34
			},
			"box": {
				"x": 8,
				"y": 14.12,
				"size": 84
			}
		},
		{
			"id": "sunburst",
			"name": "햇살",
			"path": "M50 26A24 24 0 1 1 50 74A24 24 0 1 1 50 26ZM53.8 15.7L53.8 11.8A3.8 3.8 0 0 0 46.2 11.8L46.2 15.7A3.8 3.8 0 0 0 53.8 15.7ZM70.4 22.2L72.4 18.8A3.8 3.8 0 0 0 65.8 15L63.9 18.4A3.8 3.8 0 0 0 70.4 22.2ZM81.6 36.1L85 34.2A3.8 3.8 0 0 0 81.2 27.6L77.8 29.6A3.8 3.8 0 0 0 81.6 36.1ZM84.3 53.8L88.2 53.8A3.8 3.8 0 0 0 88.2 46.2L84.3 46.2A3.8 3.8 0 0 0 84.3 53.8ZM77.8 70.4L81.2 72.4A3.8 3.8 0 0 0 85 65.8L81.6 63.9A3.8 3.8 0 0 0 77.8 70.4ZM63.9 81.6L65.8 85A3.8 3.8 0 0 0 72.4 81.2L70.4 77.8A3.8 3.8 0 0 0 63.9 81.6ZM46.2 84.3L46.2 88.2A3.8 3.8 0 0 0 53.8 88.2L53.8 84.3A3.8 3.8 0 0 0 46.2 84.3ZM29.6 77.8L27.6 81.2A3.8 3.8 0 0 0 34.2 85L36.1 81.6A3.8 3.8 0 0 0 29.6 77.8ZM18.4 63.9L15 65.8A3.8 3.8 0 0 0 18.8 72.4L22.2 70.4A3.8 3.8 0 0 0 18.4 63.9ZM15.7 46.2L11.8 46.2A3.8 3.8 0 0 0 11.8 53.8L15.7 53.8A3.8 3.8 0 0 0 15.7 46.2ZM22.2 29.6L18.8 27.6A3.8 3.8 0 0 0 15 34.2L18.4 36.1A3.8 3.8 0 0 0 22.2 29.6ZM36.1 18.4L34.2 15A3.8 3.8 0 0 0 27.6 18.8L29.6 22.2A3.8 3.8 0 0 0 36.1 18.4Z",
			"eyes": {
				"x": 56,
				"y": 49,
				"spacing": 15,
				"scale": 1.05
			},
			"eye": {
				"w": 6.09,
				"h": 16.75
			},
			"box": {
				"x": 7,
				"y": 7,
				"size": 86
			}
		},
		{
			"id": "square",
			"name": "네모",
			"path": "M34 16L66 16C76 16 82 22 82 32L82 60C82 70 76 76 66 76L34 76C24 76 18 70 18 60L18 32C18 22 24 16 34 16ZM30 72L43 72L43 83C43 86.3 40.3 89 37 89L36 89C32.7 89 30 86.3 30 83ZM57 72L70 72L70 83C70 86.3 67.3 89 64 89L63 89C59.7 89 57 86.3 57 83ZM20 41L20 55L14.5 55C11.5 55 9 52.5 9 49.5L9 46.5C9 43.5 11.5 41 14.5 41ZM80 41L85.5 41C88.5 41 91 43.5 91 46.5L91 49.5C91 52.5 88.5 55 85.5 55L80 55Z",
			"eyes": {
				"x": 56,
				"y": 43,
				"spacing": 18,
				"scale": 1.2
			},
			"eye": {
				"w": 6.96,
				"h": 19.14
			},
			"box": {
				"x": 8,
				"y": 10.5,
				"size": 84
			}
		},
		{
			"id": "star5",
			"name": "오각별",
			"path": "M46.64 16.97Q50 12 53.36 16.97L62.68 30.79Q64.69 33.77 68.15 34.77L84.18 39.37Q89.94 41.02 86.25 45.75L75.99 58.89Q73.78 61.73 73.9 65.32L74.48 81.98Q74.69 87.98 69.05 85.93L53.38 80.23Q50 79 46.62 80.23L30.95 85.93Q25.31 87.98 25.52 81.98L26.1 65.32Q26.22 61.73 24.01 58.89L13.75 45.75Q10.06 41.02 15.82 39.37L31.85 34.77Q35.31 33.77 37.32 30.79Z",
			"eyes": {
				"x": 56,
				"y": 55,
				"spacing": 13,
				"scale": 1
			},
			"eye": {
				"w": 5.8,
				"h": 15.95
			},
			"box": {
				"x": 11.32,
				"y": 11.78,
				"size": 77.37
			}
		},
		{
			"id": "flame",
			"name": "불꽃",
			"path": "M50 90C29 90 16 77 16 60C16 47 23 38 31 30C31 38 35 44 41 46C39 33 46 19 58 10C58 23 66 31 73 39C80 47 84 53 84 62C84 78 70 90 50 90Z",
			"eyes": {
				"x": 56,
				"y": 64,
				"spacing": 15,
				"scale": 1.1
			},
			"eye": {
				"w": 6.38,
				"h": 17.54
			},
			"box": {
				"x": 9,
				"y": 9,
				"size": 82
			}
		},
		{
			"id": "dewdrop",
			"name": "이슬",
			"path": "M50 10C57 22 84 45 84 64C84 80 69 92 50 92C31 92 16 80 16 64C16 45 43 22 50 10Z",
			"eyes": {
				"x": 56,
				"y": 66,
				"spacing": 15,
				"scale": 1.1
			},
			"eye": {
				"w": 6.38,
				"h": 17.54
			},
			"box": {
				"x": 8,
				"y": 9,
				"size": 84
			}
		},
		{
			"id": "dog",
			"name": "강아지",
			"path": "M50 18C63 18 78 27 80.5 45C82 57 67 66 50 66C33 66 18 57 19.5 45C22 27 37 18 50 18ZM8.5 47C8.5 37 13 25 20.5 18.5C25 14.8 31.5 15 35.5 18.5L38 24L28 41C24 44 19.5 48.5 15.5 52C12 55 8.5 52 8.5 47ZM56.5 23C57.5 16 62 10.5 68.5 8.8C74.5 7.3 80.5 9.8 82 15C83.3 20.5 80.5 28 76 34ZM40 60L60 60C67 60 71 69 71 79C71 85 67 88 61 88L39 88C33 88 29 85 29 79C29 69 33 60 40 60ZM39.5 81L47.5 81L47.5 88.5C47.5 90.7 45.7 92 43.5 92C41.3 92 39.5 90.7 39.5 88.5ZM60.5 88.5C60.5 90.7 58.7 92 56.5 92C54.3 92 52.5 90.7 52.5 88.5L52.5 81L60.5 81ZM66 79C72 79 77 76 79 70.5C80.5 66.5 85.5 67 86 71C87 79.5 78.5 86.5 66 87Z",
			"eyes": {
				"x": 56,
				"y": 43,
				"spacing": 17,
				"scale": 1.1
			},
			"eye": {
				"w": 6.38,
				"h": 17.54
			},
			"box": {
				"x": 4.47,
				"y": 7.37,
				"size": 85.63
			}
		},
		{
			"id": "sparrow",
			"name": "참새",
			"path": "M18 56A32 30 0 1 1 82 56A32 30 0 1 1 18 56ZM79 47L90 52.5Q92 54.5 90 56.5L79 62ZM24 58C16 52 10 47 8.5 41C8 38 10.5 36.5 13.5 37.5C20 40 27 45 31 51ZM46 28C44 20 48 14 54 14C52 18 53 22 56 27ZM42 82L42 82A4 4 0 0 1 46 86L46 88A4 4 0 0 1 42 92L42 92A4 4 0 0 1 38 88L38 86A4 4 0 0 1 42 82ZM58 82L58 82A4 4 0 0 1 62 86L62 88A4 4 0 0 1 58 92L58 92A4 4 0 0 1 54 88L54 86A4 4 0 0 1 58 82Z",
			"eyes": {
				"x": 56,
				"y": 52,
				"spacing": 16,
				"scale": 1.15
			},
			"eye": {
				"w": 6.67,
				"h": 18.34
			},
			"box": {
				"x": 7.44,
				"y": 10.72,
				"size": 84.56
			}
		},
		{
			"id": "duck",
			"name": "오리",
			"path": "M32 36A24 23 0 1 1 80 36A24 23 0 1 1 32 36ZM11 69A36 22 0 1 1 83 69A36 22 0 1 1 11 69ZM17 64C11 59 8 53 9 47C9.5 44.5 12 44 14 45.5C19 49 23 53 27 57ZM76 41A8 5.5 0 1 1 92 41A8 5.5 0 1 1 76 41Z",
			"eyes": {
				"x": 60,
				"y": 34,
				"spacing": 14,
				"scale": 1.1
			},
			"eye": {
				"w": 6.38,
				"h": 17.54
			},
			"box": {
				"x": 7.82,
				"y": 9.42,
				"size": 85.18
			}
		},
		{
			"id": "penguin",
			"name": "펭귄",
			"path": "M50 10C70 10 82 30 82 56C82 77 70 88 50 88C30 88 18 77 18 56C18 30 30 10 50 10ZM20 50L24 64C20 66 16 68 12 72C10 74 7 73 7 70C7 62 12 54 20 50ZM80 50C88 54 93 62 93 70C93 73 90 74 88 72C84 68 80 66 76 64ZM29 88.5A9 4.5 0 1 1 47 88.5A9 4.5 0 1 1 29 88.5ZM53 88.5A9 4.5 0 1 1 71 88.5A9 4.5 0 1 1 53 88.5Z",
			"eyes": {
				"x": 56,
				"y": 42,
				"spacing": 16,
				"scale": 1.15
			},
			"eye": {
				"w": 6.67,
				"h": 18.34
			},
			"box": {
				"x": 6,
				"y": 7.5,
				"size": 88
			}
		},
		{
			"id": "car",
			"name": "자동차",
			"path": "M14 70C11 70 9 68 9 64L9 56C9 50 13 47 19 46L27 45L36 31C38 28 41 26 45 26L63 26C67 26 70 28 72 31L80 45L83 46C88 47 91 50 91 56L91 64C91 68 89 70 86 70ZM28 61A10 10 0 1 1 28 81A10 10 0 1 1 28 61ZM72 61A10 10 0 1 1 72 81A10 10 0 1 1 72 61Z",
			"eyes": {
				"x": 56,
				"y": 52,
				"spacing": 15,
				"scale": 1
			},
			"eye": {
				"w": 5.8,
				"h": 15.95
			},
			"box": {
				"x": 8,
				"y": 11.5,
				"size": 84
			}
		},
		{
			"id": "fox",
			"name": "여우",
			"path": "M43.06 25.66C55.02 25.66 66.06 30.26 70.2 39.46L76.64 47.28C78.48 50.04 77.1 52.34 74.34 53.08C66.98 55.1 56.86 59.7 48.12 66.6Q43.06 70.28 38 66.6C29.26 59.7 19.14 55.1 11.78 53.08C9.02 52.34 7.64 50.04 9.48 47.28L15.92 39.46C20.06 30.26 31.1 25.66 43.06 25.66ZM34.92 28.63A11.04 11.04 0 1 1 15.47 35.42L16.1 15.89A3.5 3.5 0 0 1 22.27 13.74ZM70.65 35.42A11.04 11.04 0 1 1 51.2 28.63L63.85 13.74A3.5 3.5 0 0 1 70.02 15.89ZM35.7 59.7L50.42 59.7C57.78 63.38 60.54 74.42 59.62 81.78Q59.16 87.3 53.18 87.3L32.94 87.3Q26.96 87.3 26.5 81.78C25.58 74.42 28.34 63.38 35.7 59.7ZM54.01 75.86C55.04 75.83 58.23 75.91 60.19 75.64C62.14 75.38 64.32 75.08 65.73 74.26C67.14 73.45 67.62 72.05 68.63 70.74C69.63 69.43 70.69 67.89 71.75 66.42C72.8 64.95 73.92 63.56 74.97 61.94C76.01 60.33 77.2 58.65 78.02 56.7C78.85 54.75 79.45 52.28 79.9 50.24C80.36 48.19 80.6 45.4 80.73 44.43A1.47 1.47 0 0 1 83.59 43.69C84.2 44.56 86.08 46.67 87.29 48.92C88.51 51.17 90.26 54.16 90.9 57.18C91.53 60.19 91.63 63.71 91.14 67C90.65 70.29 89.77 73.96 87.97 76.9C86.19 79.84 83.38 82.59 80.4 84.65C77.41 86.72 73.58 88.69 70.07 89.3C66.58 89.89 62.35 88.84 59.4 88.27C56.45 87.7 53.53 86.25 52.35 85.86A5.06 5.06 0 0 1 54.01 75.86Z",
			"eyes": {
				"x": 49.06,
				"y": 42.22,
				"spacing": 16.56,
				"scale": 1.03
			},
			"eye": {
				"w": 5.97,
				"h": 16.43
			},
			"box": {
				"x": 7.65,
				"y": 8.59,
				"size": 84.79
			}
		},
		{
			"id": "elephant",
			"name": "코끼리",
			"path": "M48.8 18.64C70.88 18.64 86.52 34.28 86.52 58.2L86.52 78.44Q86.52 84.88 80.08 84.88L70.88 84.88Q64.9 84.88 64.9 78.9L64.9 74.76Q64.9 69.24 59.38 69.24L53.86 69.24Q48.34 69.24 48.34 74.76L48.34 78.9Q48.34 84.88 42.36 84.88L35.92 84.88Q29.94 84.88 29.94 78.44L29.94 71.08Q28.56 63.72 25.34 63.72Q23.5 63.72 23.5 69.24L23.5 76.6Q23.5 84.88 15.68 84.88Q8.32 84.88 8.32 76.6L8.32 56.36C8.32 34.28 25.8 18.64 48.8 18.64ZM81.18 54.12A2.94 2.94 0 1 1 86.45 51.48L91.47 62.74A2.39 2.39 0 0 1 87.19 64.89Z",
			"eyes": {
				"x": 37.32,
				"y": 42.56,
				"spacing": 12.88,
				"scale": .98
			},
			"eye": {
				"w": 5.68,
				"h": 15.63
			},
			"box": {
				"x": 7.32,
				"y": 9.06,
				"size": 85.4
			}
		},
		{
			"id": "camera",
			"name": "카메라",
			"path": "M18 31L25 31L30 22Q32 19 36 19L48 19Q52 19 54 22L59 31L72 31L72 27Q72 25 74 25L80 25Q82 25 82 27L82 31Q91 31 91 40L91 75Q91 84 82 84L18 84Q9 84 9 75L9 40Q9 31 18 31Z",
			"eyes": {
				"x": 56,
				"y": 55,
				"spacing": 16,
				"scale": 1.1
			},
			"eye": {
				"w": 6.38,
				"h": 17.54
			},
			"box": {
				"x": 8,
				"y": 9.5,
				"size": 84
			}
		},
		{
			"id": "moon",
			"name": "초승달",
			"path": "M71.9 17.2A40 40 0 1 0 74.7 80.6A34 34 0 0 1 71.9 17.2ZM79 34Q80.5 42.5 89 44Q80.5 45.5 79 54Q77.5 45.5 69 44Q77.5 42.5 79 34Z",
			"eyes": {
				"x": 32,
				"y": 50,
				"spacing": 13,
				"scale": 1
			},
			"eye": {
				"w": 5.8,
				"h": 15.95
			},
			"box": {
				"x": 7.97,
				"y": 8.96,
				"size": 82.03
			}
		},
		{
			"id": "flowerpot",
			"name": "화분",
			"path": "M50 18A7 7 0 1 1 50 32A7 7 0 1 1 50 18ZM50 8.5A6.5 6.5 0 1 1 50 21.5A6.5 6.5 0 1 1 50 8.5ZM59.51 15.41A6.5 6.5 0 1 1 59.51 28.41A6.5 6.5 0 1 1 59.51 15.41ZM55.88 26.59A6.5 6.5 0 1 1 55.88 39.59A6.5 6.5 0 1 1 55.88 26.59ZM44.12 26.59A6.5 6.5 0 1 1 44.12 39.59A6.5 6.5 0 1 1 44.12 26.59ZM40.49 15.41A6.5 6.5 0 1 1 40.49 28.41A6.5 6.5 0 1 1 40.49 15.41ZM47 34L53 34L53 50L47 50ZM20 46L80 46A4 4 0 0 1 84 50L84 56A4 4 0 0 1 80 60L20 60A4 4 0 0 1 16 56L16 50A4 4 0 0 1 20 46ZM21 58L79 58L73.5 86C72.8 89.5 70.5 92 67 92L33 92C29.5 92 27.2 89.5 26.5 86Z",
			"eyes": {
				"x": 56,
				"y": 75,
				"spacing": 16,
				"scale": 1.05
			},
			"eye": {
				"w": 6.09,
				"h": 16.75
			},
			"box": {
				"x": 7.25,
				"y": 7.5,
				"size": 85.5
			}
		},
		{
			"id": "bear",
			"name": "곰",
			"path": "M50 20C70 20 84 33 84 50C84 67 70 78 50 78C30 78 16 67 16 50C16 33 30 20 50 20ZM25 11A12.5 12.5 0 1 1 25 36A12.5 12.5 0 1 1 25 11ZM75 11A12.5 12.5 0 1 1 75 36A12.5 12.5 0 1 1 75 11ZM36 70L64 70C72 70 77 78 77 84C77 88 74 90 69 90L31 90C26 90 23 88 23 84C23 78 28 70 36 70Z",
			"eyes": {
				"x": 56,
				"y": 48,
				"spacing": 17,
				"scale": 1.1
			},
			"eye": {
				"w": 6.38,
				"h": 17.54
			},
			"box": {
				"x": 9.5,
				"y": 10,
				"size": 81
			}
		},
		{
			"id": "mushroom",
			"name": "버섯",
			"path": "M10 52C10 28 28 12 50 12C72 12 90 28 90 52C90 57 86 60 81 60L19 60C14 60 10 57 10 52ZM36 56L64 56L67 82C67.5 87 64 90 59 90L41 90C36 90 32.5 87 33 82Z",
			"eyes": {
				"x": 56,
				"y": 39,
				"spacing": 17,
				"scale": 1.15
			},
			"eye": {
				"w": 6.67,
				"h": 18.34
			},
			"box": {
				"x": 9,
				"y": 10,
				"size": 82
			}
		},
		{
			"id": "heart",
			"name": "하트",
			"path": "M50 88C30 74 10 58 10 36C10 22 20 12 32 12C40 12 46 16 50 23C54 16 60 12 68 12C80 12 90 22 90 36C90 58 70 74 50 88Z",
			"eyes": {
				"x": 56,
				"y": 42,
				"spacing": 17,
				"scale": 1.15
			},
			"eye": {
				"w": 6.67,
				"h": 18.34
			},
			"box": {
				"x": 9,
				"y": 9,
				"size": 82
			}
		},
		{
			"id": "fish",
			"name": "물고기",
			"path": "M56 26C76 26 91 37 91 50C91 63 76 74 56 74C36 74 20 63 20 50C20 37 36 26 56 26ZM27 50L14.5 32C12 29.5 9 31 9.3 35C10.5 45 10.5 55 9.3 65C9 69 12 70.5 14.5 68ZM42 30C46 19 56 13 68 14C70 14 71 16 70 18C68 22 66 26 64 30Z",
			"eyes": {
				"x": 64,
				"y": 49,
				"spacing": 15,
				"scale": 1.05
			},
			"eye": {
				"w": 6.09,
				"h": 16.75
			},
			"box": {
				"x": 8.29,
				"y": 2.09,
				"size": 83.71
			}
		},
		{
			"id": "apple",
			"name": "사과",
			"path": "M50 32C58 26 70 26 78 32C88 40 90 55 84 70C79 83 68 92 58 90C54 89 52 88 50 88C48 88 46 89 42 90C32 92 21 83 16 70C10 55 12 40 22 32C30 26 42 26 50 32ZM46.5 16A3 3 0 0 1 49.5 13L50.5 13A3 3 0 0 1 53.5 16L53.5 36L46.5 36ZM52 24C55 13 65 8 76 10C78 10.5 79 12 78 14C74 23 64 28 52 24Z",
			"eyes": {
				"x": 56,
				"y": 59,
				"spacing": 17,
				"scale": 1.15
			},
			"eye": {
				"w": 6.67,
				"h": 18.34
			},
			"box": {
				"x": 8.65,
				"y": 8.57,
				"size": 82.71
			}
		},
		{
			"id": "starfall",
			"name": "스타폴",
			"path": "M11.62 14.78Q9.33 10.33 13.78 12.62L46.75 29.56Q52.09 32.31 57.66 30.08L65.37 27Q72.8 24.03 74.59 31.83L76.48 40.03Q77.83 45.88 81.56 50.58L86.09 56.29Q91.06 62.55 84.4 66.98L78.32 71.01Q73.32 74.32 69.93 79.27L66.01 84.98Q61.48 91.57 55.13 86.7L49.64 82.48Q44.88 78.83 39.03 77.48L30.83 75.59Q23.03 73.8 26 66.37L29.08 58.66Q31.31 53.09 28.56 47.75Z",
			"eyes": {
				"x": 62,
				"y": 57.5,
				"spacing": 14,
				"scale": 1.05
			},
			"eye": {
				"w": 6.09,
				"h": 16.75
			},
			"box": {
				"x": 9.85,
				"y": 10.62,
				"size": 79.35
			}
		},
		{
			"id": "rover",
			"name": "로버",
			"path": "M9 28.6Q9 13 24.6 13L75.4 13Q91 13 91 28.6L91 51.4Q91 67 75.4 67L24.6 67Q9 67 9 51.4ZM36.67 63.97Q37 62 39 62L61 62Q63 62 63.33 63.97L65.51 77.04Q66 80 63 80L37 80Q34 80 34.49 77.04ZM24 81.28Q24 76 31.15 76L68.85 76Q76 76 76 81.28L76 81.72Q76 87 68.85 87L31.15 87Q24 87 24 81.72Z",
			"eyes": {
				"x": 56,
				"y": 40,
				"spacing": 18,
				"scale": 1.25
			},
			"eye": {
				"w": 7.25,
				"h": 19.94
			},
			"box": {
				"x": 8,
				"y": 8,
				"size": 84
			}
		}
	];
	const REPLACED_SHAPES = {
		"butterfly": "fox",
		"puppy": "dog",
		"toaster": "toast",
		"teardrop": "dewdrop"
	};
	const shapesById = new Map(BOT_SHAPES.map((shape) => [shape.id, shape]));

	const startedAt = typeof performance !== "undefined" ? performance.now() : 0;

	const TURN_MS = 1100;
	const WIND = .21;
	const OVER = .105;
	const WIND_END = .12;
	const ROUND_END = .78;
	const smooth$1 = (x) => x <= 0 ? 0 : x >= 1 ? 1 : x * x * (3 - 2 * x);
	function turnAngle(u) {
		if (u <= 0) return 0;
		if (u < WIND_END) return -.21 * smooth$1(u / WIND_END);
		if (u < ROUND_END) return -.21 + (2 * Math.PI + WIND + OVER) * smooth$1((u - WIND_END) / .66);
		if (u < 1) return 2 * Math.PI + OVER - OVER * smooth$1((u - ROUND_END) / .21999999999999997);
		return 0;
	}

	const TURN_RATIO = .62;
	const DEPTH_AT_062 = {
		byeol: 10.2,
		ghost: 6.7,
		cat: 4.1,
		bunny: 3.7,
		cloud: 10.2,
		chat: 9.9,
		lightbulb: 3.7,
		mug: 4.8,
		sprout: 4.1,
		rocket: 6.4,
		book: 10.4,
		magnifier: 9.7,
		shield: 8.9,
		toast: 10.1,
		controller: 10.2,
		whale: 4.4,
		sunburst: 6.5,
		square: 4.8,
		star5: 9.3,
		flame: 8.4,
		dewdrop: 8.4,
		sparrow: 4.8,
		duck: 4.3,
		penguin: 5,
		car: 10.2,
		dog: 4.7,
		fox: 4.5,
		elephant: 10.3,
		camera: 10.2,
		moon: 9.9,
		flowerpot: 3.7,
		bear: 4.1,
		mushroom: 3.7,
		heart: 9.9,
		fish: 4.1,
		apple: 9.3,
		starfall: 9.6,
		rover: 3.7
	};
	function turnDepth(id) {
		const at = DEPTH_AT_062[id];
		return at === void 0 ? void 0 : at * TURN_RATIO / .62;
	}

	const BASE_YAW = 0;
	const BASE_PITCH = 0;
	const LOOK_YAW = .32;
	const LOOK_PITCH = .18;
	const LOOK_EYES = .7;
	const TAU$2 = Math.PI * 2;
	function hashString(s) {
		let h = 2166136261;
		for (let i = 0; i < s.length; i++) {
			h ^= s.charCodeAt(i);
			h = Math.imul(h, 16777619);
		}
		return h >>> 0;
	}
	function noise(seed, n) {
		let h = (seed ^ Math.imul(n | 0, 2654435761)) >>> 0;
		h = Math.imul(h ^ h >>> 16, 2246822507);
		h = Math.imul(h ^ h >>> 13, 3266489909);
		h ^= h >>> 16;
		return (h >>> 0) / 4294967296;
	}
	const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
	const smooth = (u) => {
		const x = clamp(u, 0, 1);
		return x * x * (3 - 2 * x);
	};
	function blinkAt(seed, t) {
		const SLOT = 4.2, DUR = .19;
		const slot = Math.floor(t / SLOT);
		let closure = 0;
		for (const s of [slot - 1, slot]) {
			const start = s * SLOT + .5 + noise(seed, s * 2) * 2.9;
			const starts = noise(seed, s * 2 + 1) > .8 ? [start, start + .34] : [start];
			for (const b of starts) {
				const u = (t - b) / DUR;
				if (u > 0 && u < 1) closure = Math.max(closure, Math.sin(Math.PI * u));
			}
		}
		return closure;
	}
	function wanderAt(seed, t) {
		const SLOT = 1.9;
		const s = Math.floor(t / SLOT);
		const target = (k) => {
			if (noise(seed, 1e3 + k * 3) < .4) return [0, 0];
			return [(noise(seed, 1001 + k * 3) * 2 - 1) * .6, (noise(seed, 1002 + k * 3) * 2 - 1) * .35];
		};
		const a = target(s - 1), b = target(s);
		const e = smooth((t - s * SLOT) / .16);
		return [a[0] + (b[0] - a[0]) * e, a[1] + (b[1] - a[1]) * e];
	}
	function blendPoses(a, b, t) {
		const k = clamp(t, 0, 1);
		const mix = (x, y) => x + (y - x) * k;
		const pose = {
			yaw: mix(a.yaw, b.yaw),
			pitch: mix(a.pitch, b.pitch),
			roll: mix(a.roll, b.roll),
			lift: mix(a.lift, b.lift),
			sx: mix(a.sx, b.sx),
			sy: mix(a.sy, b.sy),
			gazeX: mix(a.gazeX, b.gazeX),
			gazeY: mix(a.gazeY, b.gazeY),
			blink: mix(a.blink, b.blink),
			squintL: mix(a.squintL, b.squintL),
			squintR: mix(a.squintR, b.squintR),
			eyeShape: b.eyeShape
		};
		if (a.eyeShape !== b.eyeShape) {
			pose.eyeShape = k < .5 ? a.eyeShape : b.eyeShape;
			pose.blink = Math.max(pose.blink, 1 - Math.abs(2 * k - 1));
		}
		return pose;
	}
	function computePose(input) {
		const pose = moodPose(input);
		const blend = input.blend;
		if (!blend || !(blend.t < 1)) return pose;
		const from = typeof blend.from === "string" ? { motion: blend.from } : blend.from;
		return blendPoses(computePose({
			...input,
			motion: from.motion,
			blend: from.blend
		}), pose, Number.isFinite(blend.t) ? blend.t : 1);
	}
	function moodPose({ seed, time, motion, gaze, reducedMotion, view }) {
		const t = reducedMotion ? 0 : time + noise(seed, 7) * 10;
		const wave = (period, phase = 0) => reducedMotion ? 0 : Math.sin(TAU$2 * t / period + phase);
		const given = gaze && Number.isFinite(gaze.x) && Number.isFinite(gaze.y) ? [clamp(gaze.x, -1, 1), clamp(gaze.y, -1, 1)] : null;
		const weight = given ? Number.isFinite(gaze?.weight) ? clamp(gaze?.weight, 0, 1) : 1 : 0;
		const sway = 1 - .7 * weight;
		const pose = {
			yaw: BASE_YAW,
			pitch: BASE_PITCH,
			roll: 0,
			lift: 0,
			sx: 1,
			sy: 1,
			gazeX: 0,
			gazeY: 0,
			blink: 0,
			squintL: 0,
			squintR: 0,
			eyeShape: "pill"
		};
		if (motion === "happy") {
			const period = .92;
			const p = reducedMotion ? .5 : (t % period + period) % period / period;
			const air = 4 * p * (1 - p);
			const land = reducedMotion ? 0 : clamp(1 - Math.min(p, 1 - p) / .12, 0, 1);
			pose.lift = reducedMotion ? 0 : -3.2 * air;
			pose.sy = 1 - .09 * land + .03 * air * (reducedMotion ? 0 : 1);
			pose.sx = 1 + .07 * land - .015 * air * (reducedMotion ? 0 : 1);
			pose.roll = 4.5 * wave(period * 2);
			pose.yaw += .1 * wave(period * 2, .6);
			pose.eyeShape = "happy";
		} else if (motion === "thinking") {
			pose.yaw += .12 + .05 * sway * wave(7.3);
			pose.pitch += .08;
			pose.roll = -5 + 1.4 * wave(4.1);
			pose.lift = -.5 * (1 - Math.cos(TAU$2 * t / 5.2)) * (reducedMotion ? 0 : 1);
			pose.gazeX = .55 + .3 * wave(5.6);
			pose.gazeY = -.8;
			pose.squintL = .22;
			pose.squintR = .32 + .1 * wave(3.1);
			if (!reducedMotion) pose.blink = blinkAt(seed, t * .7);
		} else {
			pose.yaw += .07 * sway * wave(6.1);
			pose.pitch += .04 * sway * wave(4.7, 1);
			pose.roll = 1.6 * wave(5.3, 2);
			pose.lift = reducedMotion ? 0 : -.45 * (1 - Math.cos(TAU$2 * t / 3.4));
			const breath = wave(3.4, -Math.PI / 2);
			pose.sy = 1 + .012 * breath;
			pose.sx = 1 - .008 * breath;
			if (!reducedMotion) {
				pose.blink = blinkAt(seed, t);
				[pose.gazeX, pose.gazeY] = wanderAt(seed, t);
			}
		}
		if (given && weight > 0) {
			const mix = (a, b) => a + (b - a) * weight;
			const share = reducedMotion ? 1 : LOOK_EYES;
			if (pose.eyeShape === "pill") {
				pose.gazeX = mix(pose.gazeX, given[0] * share);
				pose.gazeY = mix(pose.gazeY, given[1] * share);
			}
			if (!reducedMotion) {
				pose.yaw += weight * (given[0] * LOOK_YAW - BASE_YAW);
				pose.pitch += weight * (-given[1] * LOOK_PITCH - BASE_PITCH / 2);
			}
		}
		if (view && Number.isFinite(view.yaw) && Number.isFinite(view.pitch)) {
			pose.yaw += view.yaw;
			pose.pitch += view.pitch;
		}
		return pose;
	}

	const REST$1 = {
		x: 0,
		y: 0,
		attention: 0
	};
	const TAU$1 = .12;
	const ATTEND_TAU = .3;
	const REACH$1 = 1;
	const MIN_SIZE = 160;
	function pointerGaze(pointer, box, origin = {
		x: .5,
		y: .5
	}) {
		const reach = Math.max(box.width, box.height, MIN_SIZE) * REACH$1;
		const dx = (pointer.x - (box.left + box.width * origin.x)) / reach;
		const dy = (pointer.y - (box.top + box.height * origin.y)) / reach;
		const m = Math.hypot(dx, dy);
		if (!Number.isFinite(m) || m < 1e-9) return {
			x: 0,
			y: 0
		};
		const k = Math.tanh(m) / m;
		return {
			x: dx * k,
			y: dy * k
		};
	}
	function followStep(state, target, dt, reduced) {
		const goal = target ? {
			x: target.x,
			y: target.y,
			attention: 1
		} : REST$1;
		const step = Math.max(0, Math.min(dt, .1));
		const ease = (tau) => reduced ? 1 : 1 - Math.exp(-step / tau);
		const k = ease(target ? TAU$1 : ATTEND_TAU);
		const next = {
			x: state.x + (goal.x - state.x) * k,
			y: state.y + (goal.y - state.y) * k,
			attention: state.attention + (goal.attention - state.attention) * ease(ATTEND_TAU)
		};
		const moving = Math.abs(goal.x - next.x) > .002 || Math.abs(goal.y - next.y) > .002 || Math.abs(goal.attention - next.attention) > .002;
		return {
			state: moving ? next : goal,
			moving
		};
	}
	function followGaze(state) {
		const a = Math.min(1, Math.max(0, state.attention));
		return a > 0 ? {
			x: state.x,
			y: state.y,
			weight: a * a * (3 - 2 * a)
		} : void 0;
	}

	function drain(steps) {
		for (;;) {
			const r = steps.next();
			if (r.done) return r.value;
		}
	}

	const PATH_LIMITS = {
		maxChars: 6e3,
		maxSegments: 400,
		maxSubpaths: 16,
		coordMin: -20,
		coordMax: 120
	};
	const ARG_COUNT = {
		M: 2,
		L: 2,
		H: 1,
		V: 1,
		C: 6,
		S: 4,
		Q: 4,
		T: 2,
		A: 7,
		Z: 0
	};
	var PathError = class extends Error {};
	function tokenize(d) {
		if (/[^MmLlHhVvCcSsQqTtAaZz0-9.,eE+\-\s]/.test(d)) {
			const bad = d.match(/[^MmLlHhVvCcSsQqTtAaZz0-9.,eE+\-\s]/)[0];
			throw new PathError(`unsupported character ${JSON.stringify(bad)} (allowed commands: M L H V C S Q T A Z)`);
		}
		const tokens = [];
		const re = /([MmLlHhVvCcSsQqTtAaZz])|([+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?)|([\s,]+)/y;
		let i = 0;
		while (i < d.length) {
			re.lastIndex = i;
			const m = re.exec(d);
			if (!m) throw new PathError(`cannot parse path near ${JSON.stringify(d.slice(i, i + 12))}`);
			if (m[1]) tokens.push(m[1]);
			else if (m[2]) tokens.push(Number(m[2]));
			i = re.lastIndex;
		}
		return tokens;
	}
	function parsePath(d) {
		if (typeof d !== "string" || d.trim() === "") throw new PathError("path is empty");
		if (d.length > PATH_LIMITS.maxChars) throw new PathError(`path longer than ${PATH_LIMITS.maxChars} characters`);
		const tokens = tokenize(d);
		const out = [];
		let i = 0;
		let cx = 0, cy = 0, sx = 0, sy = 0;
		let prevC = null;
		let prevQ = null;
		let cmd = "";
		let subpaths = 0;
		let open = false;
		while (i < tokens.length) {
			const t = tokens[i];
			if (typeof t === "string") {
				cmd = t;
				i++;
				if (cmd === "Z" || cmd === "z") {
					if (!open) throw new PathError("Z without an open subpath");
					out.push({ c: "Z" });
					cx = sx;
					cy = sy;
					prevC = prevQ = null;
					open = false;
					continue;
				}
			} else if (!cmd) throw new PathError("path must start with M");
			else if (cmd === "Z" || cmd === "z") throw new PathError("numbers after Z");
			const up = cmd.toUpperCase();
			const rel = cmd !== up;
			if (out.length === 0 && up !== "M") throw new PathError("path must start with M");
			const n = ARG_COUNT[up];
			const args = [];
			for (let k = 0; k < n; k++) {
				const v = tokens[i + k];
				if (typeof v !== "number") throw new PathError(`command ${cmd} expects ${n} numbers`);
				if (!Number.isFinite(v)) throw new PathError("non-finite number");
				args.push(v);
			}
			i += n;
			const ox = rel ? cx : 0, oy = rel ? cy : 0;
			let nextC = null;
			let nextQ = null;
			switch (up) {
				case "M":
					if (open) out.push({ c: "Z" });
					cx = args[0] + ox;
					cy = args[1] + oy;
					sx = cx;
					sy = cy;
					out.push({
						c: "M",
						x: cx,
						y: cy
					});
					subpaths++;
					open = true;
					cmd = rel ? "l" : "L";
					break;
				case "L":
					cx = args[0] + ox;
					cy = args[1] + oy;
					out.push({
						c: "L",
						x: cx,
						y: cy
					});
					break;
				case "H":
					cx = args[0] + ox;
					out.push({
						c: "L",
						x: cx,
						y: cy
					});
					break;
				case "V":
					cy = args[0] + oy;
					out.push({
						c: "L",
						x: cx,
						y: cy
					});
					break;
				case "C": {
					const s = {
						c: "C",
						x1: args[0] + ox,
						y1: args[1] + oy,
						x2: args[2] + ox,
						y2: args[3] + oy,
						x: args[4] + ox,
						y: args[5] + oy
					};
					out.push(s);
					nextC = [s.x2, s.y2];
					cx = s.x;
					cy = s.y;
					break;
				}
				case "S": {
					const s = {
						c: "C",
						x1: prevC ? 2 * cx - prevC[0] : cx,
						y1: prevC ? 2 * cy - prevC[1] : cy,
						x2: args[0] + ox,
						y2: args[1] + oy,
						x: args[2] + ox,
						y: args[3] + oy
					};
					out.push(s);
					nextC = [s.x2, s.y2];
					cx = s.x;
					cy = s.y;
					break;
				}
				case "Q": {
					const s = {
						c: "Q",
						x1: args[0] + ox,
						y1: args[1] + oy,
						x: args[2] + ox,
						y: args[3] + oy
					};
					out.push(s);
					nextQ = [s.x1, s.y1];
					cx = s.x;
					cy = s.y;
					break;
				}
				case "T": {
					const x1 = prevQ ? 2 * cx - prevQ[0] : cx, y1 = prevQ ? 2 * cy - prevQ[1] : cy;
					const s = {
						c: "Q",
						x1,
						y1,
						x: args[0] + ox,
						y: args[1] + oy
					};
					out.push(s);
					nextQ = [x1, y1];
					cx = s.x;
					cy = s.y;
					break;
				}
				case "A": {
					const [rx, ry, rot, la, sw] = args;
					if (rx < 0 || ry < 0) throw new PathError("arc radii must be non-negative");
					if (la !== 0 && la !== 1 || sw !== 0 && sw !== 1) throw new PathError("arc flags must be 0 or 1, written as separate numbers");
					cx = args[5] + ox;
					cy = args[6] + oy;
					out.push({
						c: "A",
						rx,
						ry,
						rot,
						large: la,
						sweep: sw,
						x: cx,
						y: cy
					});
					break;
				}
				default: throw new PathError(`unsupported command ${cmd}`);
			}
			prevC = nextC;
			prevQ = nextQ;
			if (out.length > PATH_LIMITS.maxSegments) throw new PathError(`more than ${PATH_LIMITS.maxSegments} segments`);
		}
		if (open) out.push({ c: "Z" });
		if (subpaths > PATH_LIMITS.maxSubpaths) throw new PathError(`more than ${PATH_LIMITS.maxSubpaths} subpaths`);
		for (const s of out) for (const [k, v] of Object.entries(s)) {
			if (k === "c" || typeof v !== "number") continue;
			if (k === "rot" || k === "large" || k === "sweep") continue;
			if (v < PATH_LIMITS.coordMin || v > PATH_LIMITS.coordMax) throw new PathError(`coordinate ${v} far outside the 0..100 viewBox`);
		}
		return out;
	}
	function fmt(n) {
		const r = Math.round(n * 100) / 100;
		return (Object.is(r, -0) ? 0 : r).toString();
	}
	function serializePath(segs) {
		const parts = [];
		for (const s of segs) switch (s.c) {
			case "M":
				parts.push(`M${fmt(s.x)} ${fmt(s.y)}`);
				break;
			case "L":
				parts.push(`L${fmt(s.x)} ${fmt(s.y)}`);
				break;
			case "C":
				parts.push(`C${fmt(s.x1)} ${fmt(s.y1)} ${fmt(s.x2)} ${fmt(s.y2)} ${fmt(s.x)} ${fmt(s.y)}`);
				break;
			case "Q":
				parts.push(`Q${fmt(s.x1)} ${fmt(s.y1)} ${fmt(s.x)} ${fmt(s.y)}`);
				break;
			case "A":
				parts.push(`A${fmt(s.rx)} ${fmt(s.ry)} ${fmt(s.rot)} ${s.large} ${s.sweep} ${fmt(s.x)} ${fmt(s.y)}`);
				break;
			case "Z": parts.push("Z");
		}
		return parts.join("");
	}
	function sampleArc(x0, y0, s, out) {
		let { rx, ry } = s;
		const { x, y } = s;
		if (rx === 0 || ry === 0 || x0 === x && y0 === y) {
			out.push([x, y]);
			return;
		}
		const phi = s.rot * Math.PI / 180;
		const cos = Math.cos(phi), sin = Math.sin(phi);
		const dx = (x0 - x) / 2, dy = (y0 - y) / 2;
		const x1p = cos * dx + sin * dy, y1p = -sin * dx + cos * dy;
		rx = Math.abs(rx);
		ry = Math.abs(ry);
		const lambda = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry);
		if (lambda > 1) {
			const k = Math.sqrt(lambda);
			rx *= k;
			ry *= k;
		}
		const num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
		const den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
		let coef = Math.sqrt(Math.max(0, num / den));
		if (s.large === s.sweep) coef = -coef;
		const cxp = coef * rx * y1p / ry, cyp = -coef * ry * x1p / rx;
		const cx = cos * cxp - sin * cyp + (x0 + x) / 2;
		const cy = sin * cxp + cos * cyp + (y0 + y) / 2;
		const ang = (ux, uy, vx, vy) => Math.atan2(ux * vy - uy * vx, ux * vx + uy * vy);
		const t1 = ang(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry);
		let dt = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry);
		if (!s.sweep && dt > 0) dt -= 2 * Math.PI;
		if (s.sweep && dt < 0) dt += 2 * Math.PI;
		const step = 2 * Math.acos(Math.max(-1, 1 - FLATNESS / Math.max(rx, ry)));
		const steps = Math.min(256, Math.max(4, Math.ceil(Math.abs(dt) / step)));
		for (let k = 1; k <= steps; k++) {
			const t = t1 + dt * k / steps;
			const ex = rx * Math.cos(t), ey = ry * Math.sin(t);
			out.push([cos * ex - sin * ey + cx, sin * ex + cos * ey + cy]);
		}
	}
	const FLATNESS = .02;
	function flattenPath(segs) {
		const polys = [];
		let cur = [];
		let px = 0, py = 0;
		for (const s of segs) switch (s.c) {
			case "M":
				if (cur.length) polys.push(cur);
				cur = [[s.x, s.y]];
				px = s.x;
				py = s.y;
				break;
			case "L":
				cur.push([s.x, s.y]);
				px = s.x;
				py = s.y;
				break;
			case "C": {
				const m = Math.max(Math.hypot(px - 2 * s.x1 + s.x2, py - 2 * s.y1 + s.y2), Math.hypot(s.x1 - 2 * s.x2 + s.x, s.y1 - 2 * s.y2 + s.y));
				const n = Math.min(128, Math.max(2, Math.ceil(Math.sqrt(.75 * m / FLATNESS))));
				for (let k = 1; k <= n; k++) {
					const t = k / n, u = 1 - t;
					cur.push([u * u * u * px + 3 * u * u * t * s.x1 + 3 * u * t * t * s.x2 + t * t * t * s.x, u * u * u * py + 3 * u * u * t * s.y1 + 3 * u * t * t * s.y2 + t * t * t * s.y]);
				}
				px = s.x;
				py = s.y;
				break;
			}
			case "Q": {
				const n = Math.min(128, Math.max(2, Math.ceil(Math.sqrt(.25 * Math.hypot(px - 2 * s.x1 + s.x, py - 2 * s.y1 + s.y) / FLATNESS))));
				for (let k = 1; k <= n; k++) {
					const t = k / n, u = 1 - t;
					cur.push([u * u * px + 2 * u * t * s.x1 + t * t * s.x, u * u * py + 2 * u * t * s.y1 + t * t * s.y]);
				}
				px = s.x;
				py = s.y;
				break;
			}
			case "A":
				sampleArc(px, py, s, cur);
				px = s.x;
				py = s.y;
				break;
			case "Z":
				if (cur.length) {
					polys.push(cur);
					px = cur[0][0];
					py = cur[0][1];
				}
				cur = [];
		}
		if (cur.length) polys.push(cur);
		return polys.filter((p) => p.length >= 3);
	}
	function winding(polys, x, y) {
		let w = 0;
		for (const poly of polys) for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
			const [xi, yi] = poly[i];
			const [xj, yj] = poly[j];
			if (yj <= y) {
				if (yi > y && (xi - xj) * (y - yj) - (x - xj) * (yi - yj) > 0) w++;
			} else if (yi <= y && (xi - xj) * (y - yj) - (x - xj) * (yi - yj) < 0) w--;
		}
		return w;
	}
	function isInside(polys, x, y) {
		return winding(polys, x, y) !== 0;
	}
	function insideRow(polys, y, xs, out) {
		const hits = [];
		for (const poly of polys) for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
			const [xj, yj] = poly[j], [xi, yi] = poly[i];
			if (yj <= y && yi > y) hits.push([xj + (y - yj) * (xi - xj) / (yi - yj), 1]);
			else if (yi <= y && yj > y) hits.push([xj + (y - yj) * (xi - xj) / (yi - yj), -1]);
		}
		hits.sort((a, b) => a[0] - b[0]);
		let w = 0, h = 0;
		for (let k = 0; k < xs.length; k++) {
			while (h < hits.length && hits[h][0] < xs[k]) w += hits[h++][1];
			out[k] = w !== 0 ? 1 : 0;
		}
	}
	function bounds(polys) {
		const b = {
			minX: Infinity,
			minY: Infinity,
			maxX: -Infinity,
			maxY: -Infinity
		};
		for (const p of polys) for (const [x, y] of p) {
			if (x < b.minX) b.minX = x;
			if (y < b.minY) b.minY = y;
			if (x > b.maxX) b.maxX = x;
			if (y > b.maxY) b.maxY = y;
		}
		return b;
	}
	function* filledAreaSteps(polys, b = bounds(polys)) {
		let n = 0;
		const xs = [];
		for (let x = Math.floor(b.minX) + .5; x < b.maxX; x += 1) xs.push(x);
		const row = new Uint8Array(xs.length);
		for (let y = Math.floor(b.minY) + .5; y < b.maxY; y += 1) {
			insideRow(polys, y, xs, row);
			for (const v of row) n += v;
			yield;
		}
		return n;
	}
	function splitSubpaths(segs) {
		const out = [];
		for (const s of segs) {
			if (s.c === "M") out.push([]);
			out[out.length - 1]?.push(s);
		}
		return out;
	}

	function analyzeBody(path) {
		return drain(analyzeBodySteps(path));
	}
	function* analyzeBodySteps(path) {
		const segs = parsePath(path);
		yield;
		const polys = flattenPath(segs);
		yield;
		const b = bounds(polys);
		const holes = [];
		const subpaths = [];
		for (const sub of splitSubpaths(segs)) {
			const own = flattenPath(sub);
			yield;
			if (!own.length) continue;
			const ob = bounds(own);
			let inside = 0, cut = 0;
			let probe = null, cutProbe = null;
			const step = (ob.maxX - ob.minX) * (ob.maxY - ob.minY) < 900 ? .5 : 1;
			const alone = own.length === polys.length;
			const xs = [];
			for (let x = Math.floor(ob.minX) + step / 2; x < ob.maxX; x += step) xs.push(x);
			const mine = new Uint8Array(xs.length), all = new Uint8Array(xs.length);
			for (let y = Math.floor(ob.minY) + step / 2; y < ob.maxY; y += step) {
				insideRow(own, y, xs, mine);
				if (!alone) insideRow(polys, y, xs, all);
				for (let k = 0; k < xs.length; k++) {
					if (!mine[k]) continue;
					inside++;
					probe ??= [xs[k], y];
					if (!alone && !all[k]) {
						cut++;
						cutProbe ??= [xs[k], y];
					}
				}
				yield;
			}
			cut *= step * step * 4;
			inside *= step * step * 4;
			const d = serializePath(sub);
			const hole = inside > 0 && cut / inside > .6;
			if (hole) holes.push({
				d,
				area: Math.round(cut / 4)
			});
			subpaths.push({
				d,
				polys: own,
				hole,
				probe: hole ? cutProbe : probe
			});
		}
		return {
			polys,
			bounds: b,
			area: yield* filledAreaSteps(polys, b),
			holes,
			subpaths
		};
	}

	const MAX_PART_DEPTH = 30;
	function partDepth(thickness, b, volume) {
		const long = Math.max(b.maxX - b.minX, b.maxY - b.minY);
		const raw = .8 * Math.max(thickness, Math.min(.4 * long, 2.4 * thickness));
		return Math.min(30, Math.max(3, raw)) * volume;
	}
	function revolveAxis(body) {
		const b = body.bounds;
		const outlines = body.subpaths.filter((s) => !s.hole);
		if (outlines.length < 2 || b.maxX - b.minX < 1.1 * (b.maxY - b.minY)) return null;
		const axis = (b.minY + b.maxY) / 2;
		for (const o of outlines) {
			const ob = bounds(o.polys);
			if (Math.abs((ob.minY + ob.maxY) / 2 - axis) > 1.5) return null;
		}
		let filled = 0, off = 0;
		const xs = [];
		for (let x = b.minX + .5; x < b.maxX; x += 1) xs.push(x);
		const top = new Uint8Array(xs.length), bottom = new Uint8Array(xs.length);
		for (let y = b.minY + .5; y < axis; y += 1) {
			insideRow(body.polys, y, xs, top);
			insideRow(body.polys, 2 * axis - y, xs, bottom);
			for (let k = 0; k < xs.length; k++) {
				if (top[k] || bottom[k]) filled++;
				if (top[k] !== bottom[k]) off++;
			}
		}
		return filled > 0 && off / filled < .02 ? axis : null;
	}

	const hyp = (a, b, c = 0) => Math.sqrt(a * a + b * b + c * c);
	var Outline = class {
		step;
		g;
		nx;
		ny;
		x0;
		y0;
		thickness;
		constructor(polys, step = .8, soften = true) {
			this.step = step;
			const b = bounds(polys), pad = 9;
			this.x0 = b.minX - pad;
			this.y0 = b.minY - pad;
			const nx = this.nx = Math.ceil((b.maxX - b.minX + 18) / step) + 1, ny = this.ny = Math.ceil((b.maxY - b.minY + 18) / step) + 1;
			const e = [];
			for (const p of polys) for (let i = 0, j = p.length - 1; i < p.length; j = i++) e.push(p[j][0], p[j][1], p[i][0], p[i][1]);
			const E = Float64Array.from(e), g = this.g = new Float32Array(nx * ny);
			let deep = 0;
			for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
				const x = this.x0 + i * step, y = this.y0 + j * step;
				let best = 1e9, wind = 0;
				for (let k = 0; k < E.length; k += 4) {
					const ax = E[k], ay = E[k + 1], bx = E[k + 2], by = E[k + 3], dx = bx - ax, dy = by - ay;
					const l = dx * dx + dy * dy;
					let t = l > 0 ? ((x - ax) * dx + (y - ay) * dy) / l : 0;
					t = t < 0 ? 0 : t > 1 ? 1 : t;
					const ex = ax + t * dx - x, ey = ay + t * dy - y, d = ex * ex + ey * ey;
					if (d < best) best = d;
					if (ay <= y ? by > y : by <= y) {
						const side = dx * (y - ay) - (x - ax) * dy;
						if (ay <= y ? side > 0 : side < 0) wind += ay <= y ? 1 : -1;
					}
				}
				const d = Math.sqrt(best);
				g[j * nx + i] = wind ? d : -d;
				if (wind && d > deep) deep = d;
			}
			this.thickness = 2 * deep;
			if (soften) this.soften();
		}
		soften() {
			const { g, nx, ny } = this;
			let a = Float32Array.from(g), b = new Float32Array(g.length);
			for (let pass = 0; pass < 7; pass++) {
				for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
					const k = j * nx + i, l = i ? k - 1 : k, r = i < nx - 1 ? k + 1 : k, u = j ? k - nx : k, d = j < ny - 1 ? k + nx : k;
					b[k] = (a[k] * 2 + a[l] + a[r] + a[u] + a[d]) / 6;
				}
				[a, b] = [b, a];
			}
			for (let k = 0; k < g.length; k++) {
				const w = Math.min(1, Math.max(0, (g[k] - .6) / 3));
				g[k] += (a[k] - g[k]) * w * w * (3 - 2 * w);
			}
		}
		at(x, y) {
			let u = (x - this.x0) / this.step, v = (y - this.y0) / this.step, out = 0;
			const mx = this.nx - 1.001, my = this.ny - 1.001;
			if (u < 0) {
				out += u * u;
				u = 0;
			} else if (u > mx) {
				out += (u - mx) ** 2;
				u = mx;
			}
			if (v < 0) {
				out += v * v;
				v = 0;
			} else if (v > my) {
				out += (v - my) ** 2;
				v = my;
			}
			const i = u | 0, j = v | 0, fx = u - i, fy = v - j, k = j * this.nx + i, g = this.g;
			const d = (g[k] * (1 - fx) + g[k + 1] * fx) * (1 - fy) + (g[k + this.nx] * (1 - fx) + g[k + this.nx + 1] * fx) * fy;
			return out ? d - Math.sqrt(out) * this.step : d;
		}
	};
	function turned(polys, rows, lo, hi, c) {
		const a = rows ? 1 : 0, b = 1 - a, mids = [];
		let span = 0;
		for (let s = lo + .01; s < hi; s += .2) {
			const xs = [];
			for (const p of polys) for (let i = 0, j = p.length - 1; i < p.length; j = i++) {
				const m = p[j], n = p[i];
				if (m[a] <= s && n[a] > s || n[a] <= s && m[a] > s) xs.push(m[b] + (s - m[a]) * (n[b] - m[b]) / (n[a] - m[a]));
			}
			if (!xs.length) continue;
			if (xs.length !== 2) return false;
			span = Math.max(span, Math.abs(xs[1] - xs[0]));
			mids.push((xs[0] + xs[1]) / 2);
		}
		const tol = Math.max(.8, .04 * span);
		return mids.length > 0 && mids.every((m) => Math.abs(m - c) <= tol);
	}
	function plateFields(p) {
		const body = analyzeBody(p.d), solid = body.subpaths.filter((s) => !s.hole), holes = body.subpaths.filter((s) => s.hole);
		const v = p.volume ?? 1, z0 = p.z ?? 0, axisY = p.kind ? null : revolveAxis(body);
		return solid.map((o) => {
			const cuts = holes.filter((h) => h.probe && isInside(o.polys, h.probe[0], h.probe[1]));
			const polys = [...o.polys, ...cuts.flatMap((h) => h.polys)], b = bounds(o.polys), cx = (b.minX + b.maxX) / 2;
			const turnX = axisY !== null && turned(polys, false, b.minX, b.maxX, axisY);
			const turnY = !turnX && (p.kind === "turn" || !p.kind && axisY === null && solid.length > 1 && !cuts.length && turned(polys, true, b.minY, b.maxY, cx));
			const o2 = new Outline(polys, .8, !turnX && !turnY);
			if (turnY) return (x, y, z) => o2.at(cx + hyp(x - cx, (z - z0) / v), y);
			if (turnX) return (x, y, z) => o2.at(x, axisY + hyp(y - axisY, (z - z0) / v));
			const half = (p.depth ?? partDepth(o2.thickness, b, v)) / 2, rz = half * .85, rxy = Math.min(o2.thickness / 2, half) * .9;
			return (x, y, z) => {
				const sd = o2.at(x, y), q = Math.max(0, rxy - sd), w = Math.max(0, Math.abs(z - z0) - (half - rz));
				if (!w) return sd;
				const k0 = hyp(q / rxy, w / rz), k1 = hyp(q / (rxy * rxy), w / (rz * rz));
				return k1 ? Math.min(k0 * (1 - k0) / k1, rz) : rz;
			};
		});
	}
	function tubeField(t) {
		return (x, y, z) => {
			let best = -1e9;
			for (let i = 0; i < Math.max(1, t.length - 1); i++) {
				const a = t[i], b = t[i + 1] ?? a, dx = b[0] - a[0], dy = b[1] - a[1], dz = b[2] - a[2], l = dx * dx + dy * dy + dz * dz;
				let s = l ? ((x - a[0]) * dx + (y - a[1]) * dy + (z - a[2]) * dz) / l : 0;
				s = s < 0 ? 0 : s > 1 ? 1 : s;
				const d = a[3] + (b[3] - a[3]) * s - hyp(x - a[0] - s * dx, y - a[1] - s * dy, z - a[2] - s * dz);
				if (d > best) best = d;
			}
			return best;
		};
	}
	function ballField(c, r) {
		return (x, y, z) => {
			const a = (x - c[0]) / r[0], b = (y - c[1]) / r[1], d = (z - c[2]) / r[2], k0 = hyp(a, b, d), k1 = hyp(a / r[0], b / r[1], d / r[2]);
			return k1 ? k0 * (1 - k0) / k1 : Math.min(...r);
		};
	}
	function bend(pts, n = 7) {
		const out = [];
		for (let i = 0; i < pts.length - 1; i++) {
			const p = [
				pts[Math.max(0, i - 1)],
				pts[i],
				pts[i + 1],
				pts[Math.min(pts.length - 1, i + 2)]
			];
			for (let k = 0; k < n; k++) {
				const t = k / n;
				out.push([
					0,
					1,
					2,
					3
				].map((c) => .5 * (2 * p[1][c] + (p[2][c] - p[0][c]) * t + (2 * p[0][c] - 5 * p[1][c] + 4 * p[2][c] - p[3][c]) * t * t + (3 * p[1][c] - p[0][c] - 3 * p[2][c] + p[3][c]) * t ** 3)));
			}
		}
		out.push(pts[pts.length - 1]);
		return out;
	}
	const smax = (a, b, k) => {
		const h = Math.max(k - Math.abs(a - b), 0) / k;
		return Math.max(a, b) + h * h * k * .25;
	};
	const built = new Map();
	function buildForm(form) {
		const hit = built.get(form.id);
		if (hit) return hit;
		const fields = form.groups.map((g) => {
			const fs = [];
			for (const p of g.parts) {
				const own = "tube" in p ? [tubeField(p.tube)] : "ball" in p ? [ballField(p.ball, p.r)] : plateFields(p);
				for (const f of own) {
					fs.push(f);
					if (p.mirror) fs.push((x, y, z) => f(x, y, -z));
				}
			}
			const k = g.blend ?? 1.6;
			return fs.length === 1 ? fs[0] : ((x, y, z) => {
				let m = fs[0](x, y, z);
				for (let i = 1; i < fs.length; i++) m = smax(m, fs[i](x, y, z), k);
				return m;
			});
		});
		const all = (x, y, z) => {
			let m = -1e9;
			for (const f of fields) {
				const d = f(x, y, z);
				if (d > m) m = d;
			}
			return m;
		};
		const boxes = fields.map((f) => scan(f));
		const r = {
			form,
			fields,
			all,
			box: boxes.reduce((a, b) => [a[0].map((v, i) => Math.min(v, b[0][i])), a[1].map((v, i) => Math.max(v, b[1][i]))], [[
				1e9,
				1e9,
				1e9
			], [
				-1e9,
				-1e9,
				-1e9
			]]),
			boxes
		};
		built.set(form.id, r);
		return r;
	}
	function scan(f) {
		const s = 5, lo = [
			1e9,
			1e9,
			1e9
		], hi = [
			-1e9,
			-1e9,
			-1e9
		];
		for (let z = -50; z <= 50; z += s) for (let y = -8; y <= 108; y += s) for (let x = -12; x <= 112; x += s) if (f(x, y, z) > -4.5) {
			const p = [
				x,
				y,
				z
			];
			for (let i = 0; i < 3; i++) {
				lo[i] = Math.min(lo[i], p[i] - s * .6);
				hi[i] = Math.max(hi[i], p[i] + s * .6);
			}
		}
		return [lo, hi];
	}
	const STRIDE = 10;
	const EDGES = [
		0,
		1,
		1,
		2,
		3,
		1,
		4,
		5,
		1,
		6,
		7,
		1,
		0,
		2,
		2,
		1,
		3,
		2,
		4,
		6,
		2,
		5,
		7,
		2,
		0,
		4,
		4,
		1,
		5,
		4,
		2,
		6,
		4,
		3,
		7,
		4
	];
	function polygonize(val, n, o, s) {
		const [nx, ny, nz] = n, sy = nx, sz = nx * ny, ids = new Int32Array(val.length).fill(-1), pos = [], idx = [];
		const C = [
			0,
			1,
			sy,
			sy + 1,
			sz,
			sz + 1,
			sz + sy,
			sz + sy + 1
		];
		for (let k = 0; k < nz - 1; k++) for (let j = 0; j < ny - 1; j++) for (let i = 0; i < nx - 1; i++) {
			const c = k * sz + j * sy + i;
			let m = 0;
			for (let q = 0; q < 8; q++) if (val[c + C[q]] > 0) m |= 1 << q;
			if (m === 0 || m === 255) continue;
			let x = 0, y = 0, z = 0, w = 0;
			for (let e = 0; e < 36; e += 3) {
				const q = EDGES[e], r = EDGES[e + 1], bit = EDGES[e + 2];
				if ((m >> q & 1) === (m >> r & 1)) continue;
				const a = val[c + C[q]], t = a / (a - val[c + C[r]]);
				x += (q & 1) + (bit === 1 ? t : 0);
				y += (q >> 1 & 1) + (bit === 2 ? t : 0);
				z += (q >> 2 & 1) + (bit === 4 ? t : 0);
				w++;
			}
			ids[c] = pos.length / 3;
			pos.push(o[0] + (i + x / w) * s, o[1] + (j + y / w) * s, o[2] + (k + z / w) * s);
		}
		for (let k = 1; k < nz - 1; k++) for (let j = 1; j < ny - 1; j++) for (let i = 1; i < nx - 1; i++) {
			const c = k * sz + j * sy + i, a = val[c] > 0;
			for (let ax = 0; ax < 3; ax++) {
				if (a === val[c + (ax === 0 ? 1 : ax === 1 ? sy : sz)] > 0) continue;
				const u = ax === 0 ? sy : ax === 1 ? sz : 1, v = ax === 0 ? sz : ax === 1 ? 1 : sy;
				const p = ids[c - u - v], q = ids[c - v], r = ids[c], t = ids[c - u];
				if (a) idx.push(p, q, r, p, r, t);
				else idx.push(p, r, q, p, t, r);
			}
		}
		return {
			pos,
			idx
		};
	}
	function finish(pos, idx, f, all, s, smooth, colour) {
		const n = pos.length / 3;
		let nor = new Float32Array(pos.length);
		const e = s * .6;
		for (let i = 0; i < n; i++) {
			const x = pos[3 * i], y = pos[3 * i + 1], z = pos[3 * i + 2];
			nor[3 * i] = f(x - e, y, z) - f(x + e, y, z);
			nor[3 * i + 1] = f(x, y - e, z) - f(x, y + e, z);
			nor[3 * i + 2] = f(x, y, z - e) - f(x, y, z + e);
			norm(nor, 3 * i);
		}
		for (let pass = 0; pass < smooth; pass++) {
			const sum = Float32Array.from(nor);
			for (let t = 0; t < idx.length; t += 3) for (let a = 0; a < 3; a++) {
				const p = 3 * idx[t + a], q = 3 * idx[t + (a + 1) % 3];
				for (let c = 0; c < 3; c++) {
					sum[p + c] += nor[q + c] * .5;
					sum[q + c] += nor[p + c] * .5;
				}
			}
			for (let i = 0; i < n; i++) norm(sum, 3 * i);
			nor = sum;
		}
		const data = new Float32Array(n * 10);
		for (let i = 0; i < n; i++) {
			const p = 3 * i, d = i * 10;
			for (let c = 0; c < 3; c++) {
				data[d + c] = pos[p + c];
				data[d + 3 + c] = nor[p + c];
			}
			let o = 0;
			for (const r of [2.5, 6]) o += Math.max(0, r + all(pos[p] + nor[p] * r, pos[p + 1] + nor[p + 1] * r, pos[p + 2] + nor[p + 2] * r)) / r;
			data[d + 6] = Math.max(0, 1 - .42 * o);
			if (colour) colour(pos[p], pos[p + 1], pos[p + 2], data, d + 7);
		}
		return {
			data,
			index: Uint32Array.from(idx),
			count: idx.length
		};
	}
	function norm(a, i) {
		const l = hyp(a[i], a[i + 1], a[i + 2]) || 1;
		a[i] /= l;
		a[i + 1] /= l;
		a[i + 2] /= l;
	}
	function sparse(f, o, n, s) {
		const [nx, ny, nz] = n, val = new Float32Array(nx * ny * nz), B = 4, far = B * s * 1.75;
		for (let K = 0; K < nz; K += B) for (let J = 0; J < ny; J += B) for (let I = 0; I < nx; I += B) {
			const m = f(o[0] + (I + 1.5) * s, o[1] + (J + 1.5) * s, o[2] + (K + 1.5) * s), skip = Math.abs(m) > far;
			for (let k = K; k < Math.min(nz, K + B); k++) for (let j = J; j < Math.min(ny, J + B); j++) for (let i = I; i < Math.min(nx, I + B); i++) val[(k * ny + j) * nx + i] = skip ? m : f(o[0] + i * s, o[1] + j * s, o[2] + k * s);
		}
		return val;
	}
	function meshForm(form, step) {
		const b = buildForm(form);
		return b.fields.map((f, gi) => {
			const [lo, hi] = b.boxes[gi], o = [
				lo[0] - step,
				lo[1] - step,
				lo[2] - step
			], n = [
				0,
				1,
				2
			].map((i) => Math.ceil((hi[i] - lo[i]) / step) + 4);
			const { pos, idx } = polygonize(sparse(f, o, n, step), n, o, step);
			return finish(pos, idx, f, b.all, step, 2);
		});
	}
	const MS = 2.3;
	const MO = [
		-4,
		-4,
		-34
	];
	const MN = [
		48,
		48,
		31
	];
	const sampled = new Map();
	function sample(form) {
		const hit = sampled.get(form.id);
		if (hit) return hit;
		const b = buildForm(form), c = Math.cos(-(form.tilt ?? 0)), s = Math.sin(-(form.tilt ?? 0)), val = new Float32Array(MN[0] * MN[1] * MN[2]), role = new Uint8Array(val.length);
		let q = 0;
		for (let k = 0; k < MN[2]; k++) for (let j = 0; j < MN[1]; j++) for (let i = 0; i < MN[0]; i++) {
			const x = MO[0] + i * MS - 50, y = MO[1] + j * MS - 50, z = MO[2] + k * MS, X = c * x - s * y + 50, Y = s * x + c * y + 50;
			let m = -1e9;
			b.fields.forEach((f, g) => {
				const d = f(X, Y, z);
				if (d > m) {
					m = d;
					role[q] = g;
				}
			});
			val[q++] = m;
		}
		const r = {
			val,
			role
		};
		sampled.set(form.id, r);
		return r;
	}
	function morphMesh(a, b, t, ca, cb) {
		const A = sample(a), B = sample(b), n = A.val.length, v = new Float32Array(n);
		const swell = 3.2 * Math.sin(Math.PI * t);
		for (let i = 0; i < n; i++) v[i] = A.val[i] * (1 - t) + B.val[i] * t + swell;
		const read = (x, y, z) => {
			const u = Math.min(MN[0] - 1.01, Math.max(0, (x - MO[0]) / MS)), w = Math.min(MN[1] - 1.01, Math.max(0, (y - MO[1]) / MS)), q = Math.min(MN[2] - 1.01, Math.max(0, (z - MO[2]) / MS));
			const i = u | 0, j = w | 0, k = q | 0, fx = u - i, fy = w - j, fz = q - k, c = (k * MN[1] + j) * MN[0] + i, Y = MN[0], Z = MN[0] * MN[1];
			const l = (o) => (v[o] * (1 - fx) + v[o + 1] * fx) * (1 - fy) + (v[o + Y] * (1 - fx) + v[o + Y + 1] * fx) * fy;
			return l(c) * (1 - fz) + l(c + Z) * fz;
		};
		const { pos, idx } = polygonize(v, MN, MO, MS);
		return finish(pos, idx, read, read, MS, 1, (x, y, z, out, at) => {
			const u = (x - MO[0]) / MS, v2 = (y - MO[1]) / MS, w = (z - MO[2]) / MS, i0 = Math.floor(u), j0 = Math.floor(v2), k0 = Math.floor(w);
			let sum = 0;
			out[at] = out[at + 1] = out[at + 2] = 0;
			for (let k = k0 - 1; k < k0 + 3; k++) for (let j = j0 - 1; j < j0 + 3; j++) for (let i = i0 - 1; i < i0 + 3; i++) {
				if (i < 0 || j < 0 || k < 0 || i >= MN[0] || j >= MN[1] || k >= MN[2]) continue;
				const d = (i - u) ** 2 + (j - v2) ** 2 + (k - w) ** 2, g = Math.max(0, 1 - d / 3.2);
				if (!g) continue;
				const c = (k * MN[1] + j) * MN[0] + i, p = ca[A.role[c]], q = cb[B.role[c]];
				sum += g;
				for (let h = 0; h < 3; h++) out[at + h] += g * (p[h] + (q[h] - p[h]) * t);
			}
			for (let h = 0; h < 3; h++) out[at + h] /= sum || 1;
		});
	}

	const baseForm = (s) => ({
		id: s.id,
		name: s.name,
		groups: [{
			role: "body",
			parts: [{
				d: s.path,
				volume: (turnDepth(s.id) ?? 6) / 6
			}]
		}],
		eyes: {
			x: s.eyes.x - 6,
			y: s.eyes.y,
			spacing: s.eyes.spacing,
			w: s.eye.w,
			h: s.eye.h
		}
	});
	const eyes = (x, y, spacing, w = 6.5, h = 17.6) => ({
		x,
		y,
		spacing,
		w,
		h
	});
	const oval = (x, y, rx, ry) => `M${x - rx} ${y}A${rx} ${ry} 0 1 1 ${x + rx} ${y}A${rx} ${ry} 0 1 1 ${x - rx} ${y}Z`;
	const hook = () => {
		const c = [
			[33, 38],
			[33, 25],
			[41, 18],
			[51, 18],
			[61, 18],
			[69, 25],
			[69, 35],
			[69, 44],
			[62, 48],
			[56, 53],
			[52, 56.5],
			[50.5, 59],
			[50.5, 63]
		], out = [];
		for (let i = 0; i < 12; i += 3) for (let k = 0; k < 7; k++) {
			const t = k / 7, m = 1 - t;
			out.push([0, 1].map((a) => m ** 3 * c[i][a] + 3 * m * m * t * c[i + 1][a] + 3 * m * t * t * c[i + 2][a] + t ** 3 * c[i + 3][a]).concat(0, 10.5));
		}
		out.push([
			50.5,
			63,
			0,
			10.5
		]);
		return out;
	};
	const stem = "M28 24Q28 6 50 6Q72 6 72 24L62.5 57.5Q60.5 66 50 66Q39.5 66 37.5 57.5Z";
	const pencil = {
		id: "@pencil",
		name: "연필",
		tilt: -Math.PI / 4,
		host: 0,
		eyes: eyes(50, 31, 20.5, 8.5, 18),
		groups: [
			{
				role: "body",
				parts: [{
					d: "M28 15Q28 12.5 30.5 12.5L69.5 12.5Q72 12.5 72 15L72 56Q72 58.5 69.5 58.5L30.5 58.5Q28 58.5 28 56Z",
					kind: "turn"
				}]
			},
			{
				role: "pale",
				parts: [{
					d: "M31 14L31 8Q31 3 37 3L63 3Q69 3 69 8L69 14Z",
					kind: "turn"
				}]
			},
			{
				role: "light",
				parts: [{
					d: "M29.6 57L70.4 57L56 85L44 85Z",
					kind: "turn"
				}]
			},
			{
				role: "lead",
				parts: [{
					d: "M41.6 79.2L58.4 79.2L53.4 91Q50 97.5 46.6 91Z",
					kind: "turn"
				}]
			}
		]
	};
	const ask = {
		id: "@ask",
		name: "물음표",
		host: 0,
		eyes: eyes(50.5, 19.5, 12.6, 5.8, 13.5),
		groups: [{
			role: "body",
			name: "hook",
			at: [
				50.5,
				63,
				0
			],
			parts: [{ tube: hook() }]
		}, {
			role: "amber",
			name: "dot",
			at: [
				50.5,
				87,
				0
			],
			parts: [{
				ball: [
					50.5,
					87,
					0
				],
				r: [
					10,
					10,
					10
				]
			}]
		}]
	};
	const fault = {
		id: "@fault",
		name: "느낌표",
		host: 0,
		eyes: eyes(50, 26, 14.8, 6.4, 15),
		groups: [{
			role: "body",
			name: "stem",
			at: [
				50,
				66,
				0
			],
			parts: [{
				d: stem,
				kind: "turn",
				volume: .9
			}]
		}, {
			role: "danger",
			name: "dot",
			at: [
				50,
				87,
				0
			],
			parts: [{
				ball: [
					50,
					86.5,
					0
				],
				r: [
					10.5,
					10.5,
					10.5
				]
			}]
		}]
	};
	const paused = {
		id: "@paused",
		name: "누운 느낌표",
		tilt: -.52,
		host: 0,
		eyes: eyes(50, 27, 15.5, 6.4, 15),
		groups: [{
			role: "body",
			name: "stem",
			at: [
				50,
				66,
				0
			],
			parts: [{
				d: stem,
				kind: "turn",
				volume: .9
			}]
		}, {
			role: "calm",
			name: "dot",
			at: [
				50,
				87,
				0
			],
			parts: [{
				ball: [
					50,
					86.5,
					0
				],
				r: [
					10.5,
					10.5,
					10.5
				]
			}]
		}]
	};
	const moved$1 = (path, k, dx, dy) => {
		let i = 0;
		return path.replace(/-?\d+(\.\d+)?/g, (n) => (+n * k + (i++ % 2 ? dy : dx)).toFixed(2));
	};
	const spark = (x, y, r) => {
		const q = r * .2;
		return `M${x} ${y - r}Q${x + q} ${y - q} ${x + r} ${y}Q${x + q} ${y + q} ${x} ${y + r}Q${x - q} ${y + q} ${x - r} ${y}Q${x - q} ${y - q} ${x} ${y - r}Z`;
	};
	const starfall = {
		id: "@starfall",
		name: "별똥별",
		host: 0,
		eyes: eyes(36, 63, 12.4, 5.8, 15.5),
		groups: [
			{
				role: "body",
				name: "star",
				at: [
					36,
					61,
					0
				],
				parts: [{
					d: moved$1(BOT_SHAPES.find((b) => b.id === "star5").path, .86, -7, 15),
					volume: 1.15
				}]
			},
			{
				role: "amber",
				name: "tail",
				at: [
					46,
					50,
					-5
				],
				parts: [{ tube: bend([
					[
						42,
						55,
						-6,
						17
					],
					[
						57,
						43,
						-7,
						13.5
					],
					[
						73,
						27,
						-7,
						8.5
					],
					[
						92,
						9,
						-5,
						2.6
					]
				]) }]
			},
			{
				role: "pale",
				name: "spark1",
				at: [
					46,
					17,
					-4
				],
				parts: [{
					d: spark(46, 17, 11),
					depth: 8,
					z: -4
				}]
			},
			{
				role: "pale",
				name: "spark2",
				at: [
					84,
					53,
					2
				],
				parts: [{
					d: spark(84, 53, 13),
					depth: 9,
					z: 2
				}]
			}
		]
	};
	const rover = {
		id: "@rover",
		name: "로버",
		host: 0,
		eyes: eyes(48, 45, 17, 6.8, 17.5),
		groups: [
			{
				role: "body",
				name: "cab",
				at: [
					50,
					60,
					0
				],
				parts: [{
					d: "M27 25L69 25Q82 25 83.5 38L85.5 57Q86.5 66 77 66L23 66Q14 66 14 57L14 38Q14 25 27 25Z",
					depth: 34
				}]
			},
			{
				role: "dark",
				name: "wheelA",
				at: [
					29,
					74,
					0
				],
				parts: [{
					d: oval(29, 74, 14, 14),
					depth: 11,
					z: 14.5,
					mirror: true
				}]
			},
			{
				role: "dark",
				name: "wheelB",
				at: [
					71,
					74,
					0
				],
				parts: [{
					d: oval(71, 74, 14, 14),
					depth: 11,
					z: 14.5,
					mirror: true
				}]
			},
			{
				role: "pale",
				name: "hubA",
				at: [
					29,
					74,
					0
				],
				parts: [{
					d: "M29 67.5L35.5 74L29 80.5L22.5 74Z",
					depth: 14.5,
					z: 14.5,
					mirror: true
				}]
			},
			{
				role: "pale",
				name: "hubB",
				at: [
					71,
					74,
					0
				],
				parts: [{
					d: "M71 67.5L77.5 74L71 80.5L64.5 74Z",
					depth: 14.5,
					z: 14.5,
					mirror: true
				}]
			},
			{
				role: "dark",
				name: "mast",
				at: [
					66,
					28,
					0
				],
				parts: [{ tube: [[
					66,
					28,
					0,
					2.6
				], [
					70,
					13,
					0,
					2.6
				]] }]
			},
			{
				role: "amber",
				name: "lamp",
				at: [
					66,
					28,
					0
				],
				parts: [{
					ball: [
						70.5,
						10,
						0
					],
					r: [
						6.6,
						6.6,
						6.6
					]
				}]
			}
		]
	};
	const squirrel = {
		id: "squirrel",
		name: "다람쥐",
		eyes: eyes(37, 41, 16.5, 6.5, 17.5),
		groups: [{
			role: "body",
			blend: 2.2,
			parts: [
				{
					d: "M37 23C52 23 61 31 61 43C61 55 51 61.5 37 61.5C23 61.5 13 55 13 43C13 31 22 23 37 23Z",
					depth: 34
				},
				{ tube: [[
					24.5,
					30,
					0,
					8
				], [
					20,
					17.5,
					-1,
					4
				]] },
				{ tube: [[
					49.5,
					30,
					0,
					8
				], [
					54,
					17.5,
					-1,
					4
				]] },
				{
					ball: [
						40,
						72,
						0
					],
					r: [
						19.5,
						18.5,
						16.5
					]
				},
				{
					ball: [
						29.5,
						87,
						7
					],
					r: [
						8,
						4.6,
						8
					]
				},
				{
					ball: [
						49,
						87,
						7
					],
					r: [
						8,
						4.6,
						8
					]
				},
				{ tube: bend([
					[
						52,
						82,
						-9,
						7
					],
					[
						68,
						81,
						-13,
						9.5
					],
					[
						77,
						66,
						-14,
						12.5
					],
					[
						73,
						46,
						-13,
						13
					],
					[
						71,
						28,
						-12,
						12
					],
					[
						81,
						17,
						-11,
						9.5
					],
					[
						89,
						24,
						-10,
						5.5
					]
				]) }
			]
		}]
	};
	const fox = {
		id: "fox",
		name: "여우",
		eyes: eyes(43, 41, 18, 6.5, 17.5),
		groups: [{
			role: "body",
			blend: 2,
			parts: [
				{
					d: "M43 23C56 23 68 28 72.5 38L79.5 46.5C81.5 49.5 80 52 77 52.8C69 55 58 60 48.5 67.5Q43 71.5 37.5 67.5C28 60 17 55 9 52.8C6 52 4.5 49.5 6.5 46.5L13.5 38C18 28 30 23 43 23Z",
					depth: 34
				},
				{ tube: [[
					25,
					34,
					0,
					12
				], [
					17.5,
					12.5,
					-1,
					3.8
				]] },
				{ tube: [[
					61,
					34,
					0,
					12
				], [
					68.5,
					12.5,
					-1,
					3.8
				]] },
				{ tube: [[
					43,
					57,
					7,
					7
				], [
					43,
					60.5,
					19,
					3.6
				]] },
				{
					d: "M35 60L51 60C59 64 62 76 61 84Q60.5 90 54 90L32 90Q25.5 90 25 84C24 76 27 64 35 60Z",
					depth: 25
				},
				{ tube: bend([
					[
						54,
						83,
						-8,
						5.5
					],
					[
						70,
						84,
						-11,
						8.5
					],
					[
						83,
						73,
						-11,
						10.5
					],
					[
						88,
						57,
						-9,
						7
					],
					[
						85.5,
						43,
						-7,
						1.6
					]
				]) }
			]
		}]
	};
	const elephantArch = {
		id: "elephant-arch",
		name: "아치 코끼리",
		eyes: eyes(31, 43, 14, 6.2, 16.5),
		groups: [{
			role: "body",
			blend: 2,
			parts: [
				{
					d: "M50 17C74 17 91 34 91 60L91 82Q91 89 84 89L74 89Q67.5 89 67.5 82.5L67.5 78Q67.5 72 61.5 72L55.5 72Q49.5 72 49.5 78L49.5 82.5Q49.5 89 43 89L36 89Q29.5 89 29.5 82L29.5 74Q28 66 24.5 66Q22.5 66 22.5 72L22.5 80Q22.5 89 14 89Q6 89 6 80L6 58C6 34 25 17 50 17Z",
					depth: 34
				},
				{
					d: "M50 30C61 27 71 34 71 46C71 58 62 64 54.5 60C48 56.5 45.5 48 45.5 40C45.5 34 46.5 31 50 30Z",
					depth: 8,
					z: 18,
					mirror: true
				},
				{ tube: [[
					89,
					55,
					0,
					3.2
				], [
					94,
					66,
					0,
					2.6
				]] }
			]
		}]
	};
	const elephantBall = {
		id: "elephant-ball",
		name: "공 코끼리",
		eyes: eyes(50, 43, 27, 6.6, 18),
		groups: [{
			role: "body",
			blend: 2.4,
			parts: [
				{
					ball: [
						50,
						52,
						0
					],
					r: [
						32,
						33,
						27
					]
				},
				{
					d: "M26 26C14 19 3 26 3 41C3 55 13 63 23 57C29 53 30 32 26 26Z",
					depth: 8,
					z: -5
				},
				{
					d: "M74 26C86 19 97 26 97 41C97 55 87 63 77 57C71 53 70 32 74 26Z",
					depth: 8,
					z: -5
				},
				{
					ball: [
						35,
						84,
						9
					],
					r: [
						9.5,
						7,
						9.5
					]
				},
				{
					ball: [
						65,
						84,
						9
					],
					r: [
						9.5,
						7,
						9.5
					]
				},
				{
					ball: [
						35,
						84,
						-11
					],
					r: [
						9,
						7,
						8
					]
				},
				{
					ball: [
						65,
						84,
						-11
					],
					r: [
						9,
						7,
						8
					]
				}
			]
		}, {
			role: "body",
			parts: [{ tube: bend([
				[
					50,
					59,
					18,
					10
				],
				[
					50,
					69,
					28,
					8.4
				],
				[
					50,
					71,
					38,
					7.2
				],
				[
					50,
					63,
					43,
					6.8
				]
			]) }]
		}]
	};
	const elephantWalk = {
		id: "elephant-walk",
		name: "걷는 코끼리",
		eyes: eyes(33, 44, 13.5, 6.2, 16.5),
		groups: [{
			role: "body",
			blend: 2.6,
			parts: [
				{
					ball: [
						62,
						53,
						0
					],
					r: [
						29,
						22,
						20
					]
				},
				{
					ball: [
						34,
						44,
						0
					],
					r: [
						21.5,
						21,
						19
					]
				},
				{ tube: bend([
					[
						20,
						51,
						0,
						8.5
					],
					[
						9.5,
						45,
						0,
						7
					],
					[
						7.5,
						31,
						0,
						6
					],
					[
						12,
						19,
						0,
						5.4
					],
					[
						21,
						14,
						0,
						5.6
					]
				]) },
				{
					d: "M50 26C60 24 68 32 67 44C66 54 59 59 53 55C48 51 46 44 46 36C46 30 47 27 50 26Z",
					depth: 7,
					z: 18.5,
					mirror: true
				},
				{
					tube: [[
						45,
						66,
						10,
						8.6
					], [
						45,
						81,
						10,
						8.6
					]],
					mirror: true
				},
				{
					tube: [[
						78,
						64,
						10,
						8.6
					], [
						78,
						81,
						10,
						8.6
					]],
					mirror: true
				},
				{ tube: bend([
					[
						88,
						46,
						0,
						3
					],
					[
						94,
						54,
						0,
						2.6
					],
					[
						95,
						64,
						0,
						3.6
					]
				]) }
			]
		}]
	};
	const bunnyBody = {
		id: "bunny-body",
		name: "몸 있는 토끼",
		eyes: eyes(50, 47, 16, 6.4, 17),
		groups: [{
			role: "body",
			blend: 2,
			parts: [
				{
					d: "M50 28C66 28 76.5 36 76.5 48C76.5 60 66 66.5 50 66.5C34 66.5 23.5 60 23.5 48C23.5 36 34 28 50 28Z",
					depth: 33
				},
				{ tube: [[
					37,
					33,
					0,
					7.4
				], [
					31.5,
					13,
					-1,
					6.4
				]] },
				{ tube: [[
					63,
					33,
					0,
					7.4
				], [
					70,
					13,
					-1,
					6.4
				]] },
				{
					ball: [
						50,
						76,
						0
					],
					r: [
						18.5,
						15.5,
						15.5
					]
				},
				{
					ball: [
						39,
						88,
						7
					],
					r: [
						9,
						4.8,
						9.5
					]
				},
				{
					ball: [
						61,
						88,
						7
					],
					r: [
						9,
						4.8,
						9.5
					]
				},
				{
					ball: [
						50,
						79,
						-17
					],
					r: [
						7,
						7,
						6.5
					]
				}
			]
		}]
	};

	function parseHex(input) {
		if (typeof input !== "string") return null;
		const m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(input.trim());
		if (!m) return null;
		let h = m[1];
		if (h.length === 3) h = h[0] + h[0] + h[1] + h[1] + h[2] + h[2];
		return [
			parseInt(h.slice(0, 2), 16),
			parseInt(h.slice(2, 4), 16),
			parseInt(h.slice(4, 6), 16)
		];
	}
	function mix(a, b, t) {
		return [
			a[0] + (b[0] - a[0]) * t,
			a[1] + (b[1] - a[1]) * t,
			a[2] + (b[2] - a[2]) * t
		];
	}
	function shade(c, t) {
		const max = Math.max(...c);
		return mix(c, [
			c[0] * .35 - (max - c[0]) * .1,
			c[1] * .35 - (max - c[1]) * .1,
			c[2] * .35 - (max - c[2]) * .1
		], t);
	}
	function tint(c, t) {
		return mix(c, [
			255,
			255,
			255
		], t);
	}

	const VS = `#version 300 es
in vec3 p; in vec3 n; in float ao; in vec3 c;
uniform mat4 M; uniform mat3 N; uniform mat4 L; uniform mat3 LN;
out vec3 vn, vm, vp, vc; out float va;
void main(){ vec4 q=L*vec4(p,1.); vm=n; vp=p; vn=N*(LN*n); va=ao; vc=c; gl_Position=M*q; }`;
	const FS = `#version 300 es
precision highp float;
in vec3 vn, vm, vp, vc; in float va; out vec4 o;
uniform vec3 base, deep, high, ink; uniform float vertexColour, lit;
uniform float eyesOn, tilt; uniform vec4 eye; uniform vec4 look; uniform vec3 lids; uniform float arc;
float pill(vec2 q, vec2 h){ q=abs(q)-vec2(0.,h.y-h.x); q.y=max(q.y,0.); return length(q)-h.x; }
void main(){
  vec3 b=mix(base,vc,vertexColour), n=normalize(vn);
  vec3 dk=mix(deep,b*vec3(.52,.47,.56),vertexColour), hi=mix(high,mix(b,vec3(1.),.4),vertexColour);
  float d=dot(n,normalize(vec3(-.42,-.72,.66)));
  float w=smoothstep(-.72,.62,d)*mix(1.,va,.75);
  vec3 col=mix(dk,b,w);
  col=mix(col,hi,.55*smoothstep(.70,1.,d)*va);
  col=mix(col,hi,.16*pow(clamp(1.-n.z,0.,1.),2.5));
  col=mix(b,col,lit);
  if(eyesOn>.5){
    float s=sin(-tilt),k=cos(-tilt); vec2 q=vp.xy-50.; q=vec2(k*q.x-s*q.y,s*q.x+k*q.y)+50.;
    float a=0.; float px=fwidth(q.x)+fwidth(q.y);
    for(int i=0;i<2;i++){
      float side=i==0?-1.:1.; vec2 e=q-vec2(eye.x+side*eye.z*.5+look.x,eye.y+look.y);
      float open=i==0?look.z:look.w; vec2 h=vec2(eye.w*.5, 0.); h.y=max(arc>0.?0.:lids.x*.5*open,h.x*.62);
      float f=pill(e-vec2(0.,(lids.x*.5-h.y)*.25),vec2(min(h.x,h.y),h.y)); if(h.y<h.x) f=pill(e.yx,vec2(h.y,h.x));
      if(lids.y>.001) f=max(f,-(e.y+lids.x*.5*lids.y-side*e.x*lids.z));
      if(arc>.01){ float ra=eye.w*.86; vec2 u=vec2(abs(e.x),e.y+eye.w*.45), sc=vec2(.87,.49); f=(sc.y*u.x>sc.x*u.y?length(u-sc*ra):abs(length(u)-ra))-eye.w*.2; }
      a=max(a,1.-smoothstep(-.5,.5,f/max(px*.7,.02)));
    }
    a*=smoothstep(.02,.14,vm.z); col=mix(col,ink,a);
  }
  o=vec4(col,1.);
}`;
	const REACH = 1.44;
	let gl = null;
	let surface = null;
	let prog;
	let U = {};
	let dynamic = null;
	const parts = new Map();
	const stats = {
		meshes: 0,
		meshMs: 0,
		triangles: 0,
		drawMs: 0,
		draws: 0
	};
	let failed = false;
	function start() {
		if (gl) return true;
		if (failed) return false;
		surface = document.createElement("canvas");
		surface.width = surface.height = 1;
		gl = surface.getContext("webgl2", {
			antialias: true,
			alpha: true,
			premultipliedAlpha: true,
			powerPreference: "low-power"
		});
		if (!gl) {
			failed = true;
			return false;
		}
		const own = surface;
		surface.addEventListener("webglcontextlost", (e) => {
			if (surface !== own) return;
			e.preventDefault();
			gl = null;
			dynamic = null;
			parts.clear();
			surface = null;
		});
		const sh = (t, s) => {
			const x = gl.createShader(t);
			gl.shaderSource(x, s);
			gl.compileShader(x);
			if (!gl.getShaderParameter(x, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(x) ?? "shader");
			return x;
		};
		prog = gl.createProgram();
		gl.attachShader(prog, sh(gl.VERTEX_SHADER, VS));
		gl.attachShader(prog, sh(gl.FRAGMENT_SHADER, FS));
		[
			"p",
			"n",
			"ao",
			"c"
		].forEach((a, i) => gl.bindAttribLocation(prog, i, a));
		gl.linkProgram(prog);
		if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog) ?? "link");
		U = {};
		for (const u of [
			"M",
			"N",
			"L",
			"LN",
			"base",
			"deep",
			"high",
			"ink",
			"vertexColour",
			"lit",
			"eyesOn",
			"tilt",
			"eye",
			"look",
			"lids",
			"arc"
		]) U[u] = gl.getUniformLocation(prog, u);
		return true;
	}
	const solidSupported = () => start();
	function release() {
		if (!gl) return;
		const g = gl, c = surface;
		gl = null;
		surface = null;
		dynamic = null;
		parts.clear();
		g.getExtension("WEBGL_lose_context")?.loseContext();
		c.width = c.height = 0;
	}
	function upload(m, usage, into) {
		const g = gl, vao = into?.vao ?? g.createVertexArray(), vb = into?.vb ?? g.createBuffer(), ib = into?.ib ?? g.createBuffer();
		g.bindVertexArray(vao);
		g.bindBuffer(g.ARRAY_BUFFER, vb);
		g.bufferData(g.ARRAY_BUFFER, m.data, usage);
		g.bindBuffer(g.ELEMENT_ARRAY_BUFFER, ib);
		g.bufferData(g.ELEMENT_ARRAY_BUFFER, m.index, usage);
		[
			[
				0,
				3,
				0
			],
			[
				1,
				3,
				3
			],
			[
				2,
				1,
				6
			],
			[
				3,
				3,
				7
			]
		].forEach(([i, n, o]) => {
			g.enableVertexAttribArray(i);
			g.vertexAttribPointer(i, n, g.FLOAT, false, 10 * 4, o * 4);
		});
		return {
			vao,
			vb,
			ib
		};
	}
	function meshes(form, coarse) {
		const key = `${form.id}|${coarse ? 1 : 0}`;
		let hit = parts.get(key);
		if (!hit) {
			const t = performance.now();
			hit = meshForm(form, coarse ? 2.1 : 1.15).map((m) => {
				stats.triangles += m.count / 3;
				return {
					vao: upload(m, gl.STATIC_DRAW).vao,
					count: m.count,
					big: true
				};
			});
			parts.set(key, hit);
			stats.meshes++;
			stats.meshMs += performance.now() - t;
		}
		return hit;
	}
	const hasMesh = (f, coarse) => parts.has(`${f.id}|${coarse ? 1 : 0}`);
	const rgb = (c) => c.map((v) => v / 255);
	const mul = (a, b) => {
		const o = new Array(16).fill(0);
		for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) for (let k = 0; k < 4; k++) o[c * 4 + r] += a[k * 4 + r] * b[c * 4 + k];
		return o;
	};
	const move = (x, y, z = 0) => [
		1,
		0,
		0,
		0,
		0,
		1,
		0,
		0,
		0,
		0,
		1,
		0,
		x,
		y,
		z,
		1
	];
	const grow = (x, y, z = 1) => [
		x,
		0,
		0,
		0,
		0,
		y,
		0,
		0,
		0,
		0,
		z,
		0,
		0,
		0,
		0,
		1
	];
	const spin = (a) => {
		const c = Math.cos(a), s = Math.sin(a);
		return [
			c,
			s,
			0,
			0,
			-s,
			c,
			0,
			0,
			0,
			0,
			1,
			0,
			0,
			0,
			0,
			1
		];
	};
	const chain = (...m) => m.reduce(mul);
	const view = (yaw, pitch) => {
		const cY = Math.cos(yaw), sY = Math.sin(yaw), cP = Math.cos(pitch), sP = Math.sin(pitch);
		return [
			cY,
			sY * sP,
			-cP * sY,
			0,
			0,
			cP,
			sP,
			0,
			sY,
			-cY * sP,
			cP * cY,
			0,
			0,
			0,
			0,
			1
		];
	};
	const rot3 = (m) => [
		m[0],
		m[1],
		m[2],
		m[4],
		m[5],
		m[6],
		m[8],
		m[9],
		m[10]
	];
	function drawShots(shots) {
		if (!shots.length || !start()) return;
		const began = performance.now(), MAX = Math.min(4096, gl.getParameter(gl.MAX_RENDERBUFFER_SIZE) || 2048);
		let batch = [], x = 0, y = 0, row = 0;
		for (const s of [...shots].sort((a, b) => b.px - a.px)) {
			const w = Math.min(MAX, Math.max(1, Math.ceil(s.px)));
			if (x + w > MAX) {
				x = 0;
				y += row + 2;
				row = 0;
			}
			if (y + w > MAX) {
				flush(batch);
				batch = [];
				x = y = row = 0;
			}
			batch.push({
				s,
				x,
				y,
				w
			});
			x += w + 2;
			row = Math.max(row, w);
		}
		flush(batch);
		stats.drawMs += performance.now() - began;
		stats.draws += shots.length;
	}
	function flush(batch) {
		if (!batch.length || !start()) return;
		const g = gl;
		const needW = Math.max(1, ...batch.map((b) => b.x + b.w));
		const needH = Math.max(1, ...batch.map((b) => b.y + b.w));
		if (surface.width !== needW || surface.height !== needH) {
			surface.width = needW;
			surface.height = needH;
		}
		const H = surface.height;
		g.useProgram(prog);
		g.enable(g.DEPTH_TEST);
		g.disable(g.CULL_FACE);
		g.disable(g.SCISSOR_TEST);
		g.clearColor(0, 0, 0, 0);
		g.clear(g.COLOR_BUFFER_BIT | g.DEPTH_BUFFER_BIT);
		for (const { s, x, y, w } of batch) {
			const list = s.mesh ? null : meshes(s.form, s.coarse), { pose: p, frame: f } = s;
			g.useProgram(prog);
			g.viewport(x, H - y - w, w, w);
			const cx = f.x + f.size / 2, cy = f.y + f.size / 2, k = 2 / (f.size * REACH / .92);
			const clip = chain([
				k,
				0,
				0,
				0,
				0,
				-k,
				0,
				0,
				0,
				0,
				-1 / 130,
				0,
				0,
				0,
				0,
				1
			], move(-cx, -cy));
			const body = chain(move(p.x + p.px, p.y + p.py), spin(p.roll), grow(p.sx, p.sy), move(-p.px, -p.py), move(cx, cy), view(p.yaw, p.pitch), move(-cx, -cy), move(50, 50), spin(s.tilt), move(-50, -50));
			const n = chain(spin(p.roll), view(p.yaw, p.pitch), spin(s.tilt));
			g.uniformMatrix4fv(U.M, false, chain(clip, body));
			g.uniformMatrix3fv(U.N, false, rot3(n));
			g.uniform1f(U.lit, s.lit ? 1 : 0);
			g.uniform3fv(U.ink, rgb(s.palette.ink));
			g.uniform1f(U.tilt, s.mesh ? eyeTilt : 0);
			g.uniform4f(U.eye, s.eyes.x, s.eyes.y, s.eyes.spacing, s.eyes.w);
			g.uniform4f(U.look, p.gx, p.gy, p.openL, p.openR);
			g.uniform3f(U.lids, s.eyes.h, p.lid, p.slope);
			g.uniform1f(U.arc, p.arc);
			if (s.mesh) {
				if (!dynamic) dynamic = upload(s.mesh, g.DYNAMIC_DRAW);
				else upload(s.mesh, g.DYNAMIC_DRAW, dynamic);
				g.uniformMatrix4fv(U.L, false, move(0, 0));
				g.uniformMatrix3fv(U.LN, false, [
					1,
					0,
					0,
					0,
					1,
					0,
					0,
					0,
					1
				]);
				g.uniform1f(U.vertexColour, 1);
				g.uniform1f(U.eyesOn, 1);
				g.drawElements(g.TRIANGLES, s.mesh.count, g.UNSIGNED_INT, 0);
				continue;
			}
			g.uniform1f(U.vertexColour, 0);
			s.form.groups.forEach((grp, i) => {
				const m = grp.name && p.move[grp.name] || {}, at = grp.at ?? [
					50,
					50,
					0
				], c = s.palette[grp.role];
				const a = m.along ?? 0, st = m.stretch ?? 1;
				g.uniformMatrix4fv(U.L, false, chain(move(at[0] + (m.x ?? 0), at[1] + (m.y ?? 0), at[2]), spin((m.turn ?? 0) + a), grow((m.scale ?? 1) * st, m.scale ?? 1, m.scale ?? 1), spin(-a), move(-at[0], -at[1], -at[2])));
				g.uniformMatrix3fv(U.LN, false, rot3(spin(m.turn ?? 0)));
				g.uniform3fv(U.base, rgb(c));
				g.uniform3fv(U.deep, rgb(shade(c, .62)));
				g.uniform3fv(U.high, rgb(tint(c, .42)));
				g.uniform1f(U.eyesOn, i === (s.form.host ?? 0) ? 1 : 0);
				g.bindVertexArray(list[i].vao);
				g.drawElements(g.TRIANGLES, list[i].count, g.UNSIGNED_INT, 0);
			});
		}
		for (const { s, x, y, w } of batch) {
			const c = s.target, dw = c.canvas.width, dh = c.canvas.height;
			c.clearRect(0, 0, dw, dh);
			c.imageSmoothingQuality = "high";
			c.drawImage(surface, x, y, w, w, 0, 0, dw, dh);
		}
	}
	let eyeTilt = 0;
	const setEyeTilt = (t) => void (eyeTilt = t);

	const STATES = [
		"own",
		"pencil",
		"ask",
		"paused",
		"fault",
		"starfall",
		"rover"
	];
	const PHASE_STATE = {
		idle: "own",
		thinking: "own",
		done: "own",
		happy: "own",
		listening: "ask",
		working: "pencil",
		testing: "pencil",
		waiting: "ask",
		paused: "paused",
		stopped: "paused",
		error: "fault",
		failed: "fault"
	};
	const DEFAULTS = {
		shape: "cat",
		color: "#ac8560",
		state: "own",
		size: 38,
		followPointer: false,
		still: false
	};
	const LIVE_SIZE = 52;
	const MORPH_MS = 720;
	const shapeOf = (id) => BOT_SHAPES.find((s) => s.id === id);
	const REPLACEMENT = {
		fox,
		bunny: bunnyBody,
		elephant: elephantArch
	};
	const owns = new Map();
	function ownOf(id) {
		const key = id === "sf-a" ? "starfall" : id === "rv-a" ? "rover" : REPLACED_SHAPES[id] ?? id;
		let hit = owns.get(key);
		if (!hit) {
			const s = shapeOf(key);
			if (!s) return ownOf(DEFAULTS.shape);
			hit = REPLACEMENT[key] ? {
				form: REPLACEMENT[key],
				name: s.name
			} : {
				form: baseForm(s),
				box: s.box,
				name: s.name
			};
			owns.set(key, hit);
		}
		return hit;
	}
	const moving = (id, shape, group) => {
		const s = shapeOf(shape), f = baseForm(s);
		return {
			form: {
				...f,
				id,
				host: 0,
				groups: [{
					...f.groups[0],
					name: group,
					at: [
						50,
						50,
						0
					]
				}]
			},
			box: s.box,
			name: s.name
		};
	};
	let marks = null;
	const markOf = (s) => (marks ??= {
		pencil: {
			form: pencil,
			name: pencil.name
		},
		ask: {
			form: ask,
			name: ask.name
		},
		paused: {
			form: paused,
			name: paused.name
		},
		fault: {
			form: fault,
			name: fault.name
		},
		starfall: moving("@starfall", "starfall", "star"),
		rover: moving("@rover", "rover", "cab")
	})[s];
	const bodyOf = (shape, s) => s === "own" ? ownOf(shape) : markOf(s);
	const REST = {
		yaw: 0,
		pitch: 0
	};
	const RESTS = {
		own: REST,
		pencil: {
			yaw: .34,
			pitch: .12
		},
		ask: {
			yaw: .4,
			pitch: .14
		},
		paused: {
			yaw: .34,
			pitch: .24
		},
		fault: {
			yaw: .36,
			pitch: .16
		},
		starfall: REST,
		rover: REST
	};
	const frames = new Map();
	function frameOf({ form, box }) {
		if (box) return box;
		if (form.id[0] === "@") return {
			x: 0,
			y: 0,
			size: 100
		};
		let r = frames.get(form.id);
		if (!r) {
			const [a, b] = buildForm(form).box, s = Math.max(b[0] - a[0], b[1] - a[1]) - 2;
			r = {
				x: (a[0] + b[0] - s) / 2,
				y: (a[1] + b[1] - s) / 2,
				size: s
			};
			frames.set(form.id, r);
		}
		return r;
	}
	const DARK_EYE = "#151515";
	const LIGHT_EYE = "#fafaff";
	function eyeInk(color) {
		const lum = (hex) => parseHex(hex).map((v) => {
			const s = v / 255;
			return s <= .03928 ? s / 12.92 : ((s + .055) / 1.055) ** 2.4;
		}).reduce((a, v, i) => a + v * [
			.2126,
			.7152,
			.0722
		][i], 0);
		return (lum(color) + .05) / (lum(DARK_EYE) + .05) >= 2.2 ? DARK_EYE : LIGHT_EYE;
	}
	function toneOf(hex, look) {
		const c = parseHex(hex), l = c.map((v) => {
			const s = v / 255;
			return s <= .04045 ? s / 12.92 : ((s + .055) / 1.055) ** 2.4;
		});
		const L = Math.cbrt(.4122214708 * l[0] + .5363325363 * l[1] + .0514459929 * l[2]), M = Math.cbrt(.2119034982 * l[0] + .6806995451 * l[1] + .1073969566 * l[2]), S = Math.cbrt(.0883024619 * l[0] + .2817188376 * l[1] + .6299787005 * l[2]);
		const I = .2104542553 * L + .793617785 * M - .0040720468 * S, a = 1.9779984951 * L - 2.428592205 * M + .4505937099 * S, b = .0259040371 * L + .7827717662 * M - .808675766 * S;
		const i = look === "paper" ? Math.min(I, .62) : Math.max(I, .55);
		if (i === I) return c;
		const x = (i + .3963377774 * a + .2158037573 * b) ** 3, y = (i - .1055613458 * a - .0638541728 * b) ** 3, z = (i - .0894841775 * a - 1.291485548 * b) ** 3;
		return [
			4.0767416621 * x - 3.3077115913 * y + .2309699292 * z,
			-1.2684380046 * x + 2.6097574011 * y - .3413193965 * z,
			-.0041960863 * x - .7034186147 * y + 1.707614701 * z
		].map((v) => {
			const u = Math.min(1, Math.max(0, v));
			return 255 * (u <= .0031308 ? 12.92 * u : 1.055 * u ** (1 / 2.4) - .055);
		});
	}
	const H = (h) => parseHex(h);
	function paletteOf(color, look) {
		const body = toneOf(color, look), day = look === "paper";
		return {
			body,
			light: mix(H(day ? "#efd2a0" : "#f3d9ab"), body, .07),
			pale: mix(body, H("#ffffff"), .5),
			dark: H(day ? "#3a3656" : "#7d88a8"),
			lead: H(day ? "#1b1838" : "#f4ecd8"),
			amber: H("#e9c46a"),
			danger: H(day ? "#c2412d" : "#e0705a"),
			calm: H(day ? "#a7a3b8" : "#aeb6c8"),
			ink: H(eyeInk(color))
		};
	}
	let probe = null;
	function hexOf(color) {
		if (parseHex(color)) return color.trim();
		probe ??= document.createElement("canvas").getContext("2d");
		probe.fillStyle = DEFAULTS.color;
		probe.fillStyle = color;
		return parseHex(probe.fillStyle) ? probe.fillStyle : DEFAULTS.color;
	}
	const systemDark = matchMedia("(prefers-color-scheme: dark)");
	const reduced = matchMedia("(prefers-reduced-motion: reduce)");
	const lookOf = (dark) => {
		const theme = document.documentElement.dataset.theme;
		return dark ?? (theme ? theme === "dark" : systemDark.matches) ? "night" : "paper";
	};
	const S = Math.sin;
	const TAU = Math.PI * 2;
	const ease = (x) => {
		const u = Math.min(1, Math.max(0, x));
		return u * u * (3 - 2 * u);
	};
	function poseOf(state, form, f, time, seed, still, gaze) {
		const r = RESTS[state], t = still ? 0 : time + noise(seed, 7) * 10, m = computePose({
			seed,
			time: still ? 0 : time,
			motion: "idle",
			reducedMotion: still,
			gaze: still ? void 0 : gaze
		}), w = form.eyes.w;
		const follow = still ? 0 : gaze?.weight ?? 0;
		const p = {
			yaw: r.yaw + (m.yaw - BASE_YAW) - follow * (r.yaw - BASE_YAW),
			pitch: r.pitch + (m.pitch - BASE_PITCH) * .7,
			roll: m.roll * Math.PI / 180,
			x: 0,
			y: m.lift,
			sx: m.sx,
			sy: m.sy,
			px: f.x + f.size / 2,
			py: f.y + f.size * .94,
			gx: m.gazeX * w * .34,
			gy: m.gazeY * w * .3,
			openL: 1 - m.blink,
			openR: 1 - m.blink,
			lid: 0,
			slope: 0,
			arc: 0,
			move: {}
		};
		if (state === "own") return p;
		p.sx = p.sy = 1;
		p.roll = 0;
		p.y = 0;
		if (state === "pencil") {
			p.px = 82;
			p.py = 82;
			const c = t % 4.4, on = still ? 0 : ease(c / .25) * (1 - ease((c - 3.5) / .3)), k = TAU * t / .62;
			p.roll = on * (.075 * S(k) + .03 * S(k * .5));
			p.x = on * (2.6 * S(k + .8) - 1.5 + c * .8);
			p.y = on * 1.1 * S(k * 2) - (still ? 0 : (1 - on) * 3.4);
			p.yaw += on * .12 * S(k * .5);
			p.gx = 1.2;
			p.gy = 2.2;
		} else if (state === "ask") {
			const c = t % 4.2 / 4.2, lean = still ? 0 : S(TAU * Math.min(1, c / .62)) * (c < .62 ? 1 : 0), hop = still || c < .66 ? 0 : Math.abs(S(TAU * ((c - .66) / .34)));
			p.px = 50.5;
			p.py = 90;
			p.roll = -.15 * lean;
			p.yaw += .3 * lean;
			p.gx = 1.1 * lean;
			p.gy = -1.6;
			p.move = {
				hook: {
					y: -hop * 2.4,
					turn: -.05 * lean
				},
				dot: {
					y: -hop * 5.5,
					x: lean * 1.4
				}
			};
		} else if (state === "fault") {
			const q = still ? 1 : t % 2.6 / 2.6, a = q < .3 ? q / .3 : 1, jump = S(Math.PI * a), shake = .17 * S(TAU * 3 * a) * (1 - a);
			p.px = 50;
			p.py = 92;
			p.roll = shake;
			p.yaw += still ? 0 : .5 * S(TAU * 2 * a) * (1 - a);
			p.y = 0;
			p.move = {
				stem: { y: -7 * jump },
				dot: { y: -3 * jump }
			};
			p.lid = .62;
			p.slope = .42;
			p.gx = 0;
			p.gy = 0;
			p.openL = p.openR = Math.max(.2, p.openL);
		} else if (state === "paused") {
			const b = still ? 0 : S(TAU * t / 4.6);
			p.yaw = r.yaw + b * .03;
			p.pitch = r.pitch;
			p.move = {
				stem: { scale: 1 + .014 * b },
				dot: { x: .5 * b }
			};
			p.arc = 1;
			p.gx = p.gy = 0;
			p.openL = p.openR = 1;
		} else if (state === "starfall") {
			p.px = 40;
			p.py = 62;
			p.x = still ? 0 : -1.8 * S(t * 2.2);
			p.y = still ? 0 : 1.8 * S(t * 2.2);
			p.yaw = r.yaw + (still ? 0 : .22 * S(t * 1.3));
			p.roll = still ? 0 : .04 * S(t * 3.1);
			p.move = still ? {} : { star: { turn: .09 * S(t * 2.6) } };
			p.gx = -1.6;
			p.gy = 1.2;
		} else {
			const bump = still ? 0 : Math.max(0, S(t * 5.2)) * 1.3, sway = still ? 0 : S(t * .9);
			p.yaw = r.yaw + .16 * sway;
			p.py = 88;
			p.move = { cab: {
				y: -bump,
				turn: .012 * S(t * 5.2)
			} };
			p.gx = 1.3 * sway;
			p.gy = .4;
		}
		return p;
	}
	const lerp = (a, b, t) => a + (b - a) * t;
	const mixEyes = (a, b, t) => ({
		x: lerp(a.x, b.x, t),
		y: lerp(a.y, b.y, t),
		spacing: lerp(a.spacing, b.spacing, t),
		w: lerp(a.w, b.w, t),
		h: lerp(a.h, b.h, t)
	});
	function mixPose(a, b, t) {
		const o = { ...b };
		for (const k of Object.keys(b)) if (k !== "move") o[k] = lerp(a[k], b[k], t);
		o.move = {};
		if (a.arc !== b.arc) o.arc = t < .5 ? a.arc : b.arc;
		if (a.lid !== b.lid) {
			o.lid = b.lid * t;
			o.slope = b.slope * t;
		}
		return o;
	}
	let lost = false;
	function webgl() {
		if (lost) return false;
		try {
			if (solidSupported()) return true;
		} catch {}
		lost = true;
		return false;
	}
	const ratio = () => window.devicePixelRatio || 1;
	const n2 = (n) => Math.round(n * 100) / 100;
	const circle = (x, y, rx, ry = rx) => `M${n2(x - rx)} ${n2(y)}a${n2(rx)} ${n2(ry)} 0 1 0 ${n2(2 * rx)} 0a${n2(rx)} ${n2(ry)} 0 1 0 ${n2(-2 * rx)} 0Z`;
	function flatPieces(form, pal) {
		const rgb = (c) => `rgb(${c.map(Math.round).join(",")})`;
		return [...form.groups].reverse().flatMap((g) => g.parts.flatMap((p) => {
			if ("d" in p) return [p.d];
			if ("ball" in p) return [circle(p.ball[0], p.ball[1], p.r[0], p.r[1])];
			return p.tube.flatMap((a, i) => {
				const b = p.tube[i + 1];
				if (!b) return [circle(a[0], a[1], a[3])];
				const len = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1, x = (b[1] - a[1]) / len, y = (a[0] - b[0]) / len;
				return [circle(a[0], a[1], a[3]), `M${n2(a[0] + x * a[3])} ${n2(a[1] + y * a[3])}L${n2(b[0] + x * b[3])} ${n2(b[1] + y * b[3])}L${n2(b[0] - x * b[3])} ${n2(b[1] - y * b[3])}L${n2(a[0] - x * a[3])} ${n2(a[1] - y * a[3])}Z`];
			});
		}).map((d) => ({
			d,
			fill: rgb(pal[g.role])
		})));
	}
	function flatEyes(form, state, ink) {
		const e = form.eyes, fill = `rgb(${ink.join(",")})`, dx = [
			"@pencil",
			"@ask",
			"@paused",
			"@fault"
		].includes(form.id) ? 0 : 6;
		return [-1, 1].map((k) => {
			const x = e.x + dx + k * e.spacing / 2, l = x - e.w / 2, r = x + e.w / 2, t = e.y - e.h / 2, b = e.y + e.h / 2, c = e.w / 2;
			if (state === "paused") return {
				d: `M${n2(x - e.w)} ${e.y}q${n2(e.w)} ${n2(e.w)} ${n2(2 * e.w)} 0l${n2(-e.w * .25)} ${n2(-e.w * .25)}q${n2(-e.w * .75)} ${n2(e.w * .6)} ${n2(-e.w * 1.5)} 0Z`,
				fill
			};
			if (state === "fault") return {
				d: `M${n2(l)} ${n2(e.y + (k < 0 ? -3 : 1))}L${n2(r)} ${n2(e.y + (k < 0 ? 1 : -3))}L${n2(r)} ${n2(b - c)}A${c} ${c} 0 0 1 ${n2(l)} ${n2(b - c)}Z`,
				fill
			};
			return {
				d: `M${n2(l)} ${n2(t + c)}A${c} ${c} 0 0 1 ${n2(r)} ${n2(t + c)}L${n2(r)} ${n2(b - c)}A${c} ${c} 0 0 1 ${n2(l)} ${n2(b - c)}Z`,
				fill
			};
		});
	}
	function flat(o) {
		const own = bodyOf(o.shape, o.state), f = frameOf(own), pal = paletteOf(o.color, lookOf(o.dark));
		return {
			f,
			turn: (own.form.tilt ?? 0) * 180 / Math.PI,
			pieces: [...flatPieces(own.form, pal), ...flatEyes(own.form, o.state, pal.ink)]
		};
	}
	const SVG = "http://www.w3.org/2000/svg";
	function flatSvg(o) {
		const { f, turn, pieces } = flat(o), svg = document.createElementNS(SVG, "svg"), g = document.createElementNS(SVG, "g");
		svg.setAttribute("viewBox", `${f.x} ${f.y} ${f.size} ${f.size}`);
		svg.setAttribute("aria-hidden", "true");
		svg.style.cssText = "display:block;width:100%;height:100%;overflow:visible";
		g.setAttribute("transform", `rotate(${turn} 50 50)`);
		for (const { d, fill } of pieces) {
			const p = document.createElementNS(SVG, "path");
			p.setAttribute("d", d);
			p.setAttribute("fill", fill);
			g.append(p);
		}
		svg.append(g);
		return svg;
	}
	const stillArgs = new WeakMap();
	function paintStill(c) {
		const o = stillArgs.get(c), d = ratio(), px = Math.round(o.size * REACH * d);
		c.width = c.height = px;
		c.style.cssText = `width:${o.size * REACH}px;height:${o.size * REACH}px;margin:${-o.size * (REACH - 1) / 2}px`;
		const ctx = c.getContext("2d");
		releaseSoon();
		if (!webgl()) {
			const { f, turn, pieces } = flat(o), k = o.size * d / f.size, pad = (px - o.size * d) / 2;
			ctx.setTransform(k, 0, 0, k, pad - f.x * k, pad - f.y * k);
			ctx.translate(50, 50);
			ctx.rotate(turn * Math.PI / 180);
			ctx.translate(-50, -50);
			for (const { d: path, fill } of pieces) {
				ctx.fillStyle = fill;
				ctx.fill(new Path2D(path));
			}
			return;
		}
		const own = bodyOf(o.shape, o.state), form = own.form, f = frameOf(own);
		drawShots([{
			form,
			tilt: form.tilt ?? 0,
			eyes: form.eyes,
			frame: f,
			pose: poseOf(o.state, form, f, 0, 1, true),
			palette: paletteOf(o.color, lookOf(o.dark)),
			lit: false,
			px,
			coarse: o.size * d < 260,
			target: ctx
		}]);
	}
	const clean = (base, n) => {
		const o = {
			...base,
			...Object.fromEntries(Object.entries(n).filter(([, v]) => v !== void 0))
		};
		if (!STATES.includes(o.state)) o.state = "own";
		if (!(o.size > 0)) o.size = DEFAULTS.size;
		o.color = hexOf(String(o.color));
		return o;
	};
	const faces = new Set();
	const byHost = new Map();
	let raf = 0;
	let watch = null;
	let resizer = null;
	let hostVisible = true;
	let releasing = 0;
	const isPageVisible = () => !document.hidden && hostVisible;
	function setVisible(v) {
		hostVisible = Boolean(v);
		visibility();
	}
	function releaseSoon() {
		releasing ||= setTimeout(() => {
			releasing = 0;
			if (!faces.size) release();
		}, 0);
	}
	let pointer = null;
	let followers = 0;
	const moved = (e) => {
		pointer = {
			x: e.clientX,
			y: e.clientY
		};
		wake();
	};
	const left = () => {
		pointer = null;
		wake();
	};
	const out = (e) => {
		if (!e.relatedTarget) left();
	};
	const lifted = (e) => {
		if (e.pointerType !== "mouse") left();
	};
	const POINTER = [
		["pointermove", moved],
		["pointerdown", moved],
		["pointerout", out],
		["pointerup", lifted],
		["pointercancel", lifted],
		["blur", left]
	];
	function follow(on) {
		followers += on ? 1 : -1;
		if (followers === (on ? 1 : 0)) {
			for (const [n, f] of POINTER) window[on ? "addEventListener" : "removeEventListener"](n, f, { passive: true });
			if (!on) pointer = null;
		}
	}
	function redrawAll() {
		faces.forEach((f) => f.redraw());
		document.querySelectorAll("canvas.cstl-still").forEach((c) => {
			if (stillArgs.has(c)) paintStill(c);
		});
		wake();
	}
	const resized = () => {
		faces.forEach((f) => f.rescaled() && f.redraw());
		wake();
	};
	function listen(on) {
		const m = on ? "addEventListener" : "removeEventListener";
		document[m]("visibilitychange", visibility);
		window[m]("resize", resized);
		reduced[m]("change", redrawAll);
		systemDark[m]("change", redrawAll);
	}
	function visibility() {
		if (isPageVisible()) return wake();
		cancelAnimationFrame(raf);
		raf = 0;
		faces.forEach((f) => f.rest());
	}
	var Face = class {
		host;
		canvas = null;
		ctx = null;
		o;
		dirty = true;
		seen = false;
		blocked = false;
		attached = false;
		clock = performance.now();
		stamp = 0;
		last = 0;
		dpr = 0;
		rect = null;
		tree = null;
		from = null;
		began = 0;
		turning = 0;
		queued = null;
		eye = REST$1;
		stepped = 0;
		chasing = false;
		following = false;
		dead = false;
		size0;
		constructor(host, o) {
			this.host = host;
			this.o = clean(DEFAULTS, o);
			this.size0 = [host.style.width, host.style.height];
			host.classList.add("cstl-face");
			host.replaceChildren();
			if (!faces.size) {
				listen(true);
				watch = new IntersectionObserver((es) => {
					for (const e of es) byHost.get(e.target)?.reveal(e.isIntersecting);
					wake();
				}, { rootMargin: "80px" });
				if (typeof ResizeObserver === "function") {
					resizer = new ResizeObserver((es) => {
						for (const e of es) byHost.get(e.target)?.resize(e.contentRect);
						wake();
					});
				}
			}
			faces.add(this);
			byHost.set(host, this);
			watch.observe(host);
			resizer?.observe(host);
			this.seen = this.attached = host.isConnected;
			this.blocked = !!host.closest("[inert],[hidden]");
			this.observeAncestors();
			this.track();
			this.lay();
			wake();
		}
		observeAncestors() {
			this.tree?.disconnect();
			if (typeof MutationObserver !== "function") return;
			const mo = new MutationObserver(() => this.checkTree());
			mo.observe(this.host, { attributes: true, attributeFilter: ["inert", "hidden"] });
			let anc = this.host.parentElement;
			while (anc) {
				mo.observe(anc, { childList: true, attributes: true, attributeFilter: ["inert", "hidden"] });
				anc = anc.parentElement;
			}
			this.tree = mo;
		}
		checkTree() {
			if (this.host.isConnected) {
				if (!this.attached) {
					this.attached = true;
					this.observeAncestors();
				}
			} else if (this.attached) {
				this.destroy();
				return;
			}
			this.reveal(this.seen);
			wake();
		}
		resize(rect) {
			if (!rect || !(rect.width > 0 || rect.height > 0)) return;
			this.rect = { width: rect.width, height: rect.height };
			this.lay();
			this.dirty = true;
		}
		get busy() {
			return this.from !== null || this.turning > 0;
		}
		live(state) {
			const o = this.o;
			return !o.still && !reduced.matches && (state !== "own" || o.size >= LIVE_SIZE || o.followPointer);
		}
		get visible() {
			return !this.dead && this.seen && !this.blocked;
		}
		get running() {
			return !!this.canvas && this.visible && (this.busy || this.chasing || this.live(this.o.state));
		}
		reveal(seen) {
			const was = this.visible;
			this.seen = seen;
			this.blocked = !!this.host.closest("[inert],[hidden]");
			if (was && !this.visible) this.rest();
		}
		rest() {
			this.stamp = this.stepped = 0;
			if (!this.busy) return;
			this.from = null;
			this.turning = 0;
			this.dirty = true;
			this.o.state = this.queued ?? this.o.state;
			this.queued = null;
		}
		track() {
			const want = this.o.followPointer && !this.o.still;
			if (want !== this.following) {
				this.following = want;
				follow(want);
				if (!want) {
					this.eye = REST$1;
					this.chasing = false;
				}
			}
		}
		rescaled() {
			return !!this.canvas && ratio() !== this.dpr;
		}
		lay() {
			const { size } = this.o;
			this.host.style.width = this.host.style.height = `${size}px`;
			if (!webgl()) {
				this.canvas = this.ctx = null;
				this.from = null;
				this.turning = 0;
				this.host.replaceChildren(flatSvg(this.o));
				return;
			}
			if (!this.canvas) {
				this.canvas = document.createElement("canvas");
				this.canvas.setAttribute("aria-hidden", "true");
				this.ctx = this.canvas.getContext("2d");
				this.host.replaceChildren(this.canvas);
			}
			this.dpr = ratio();
			const measured = this.rect || this.host.getBoundingClientRect();
			const cssW = measured && measured.width > 0 ? measured.width : size;
			const cssH = measured && measured.height > 0 ? measured.height : cssW;
			const drawW = cssW * REACH;
			const drawH = cssH * REACH;
			const pxW = Math.max(1, Math.ceil(drawW * this.dpr));
			const pxH = Math.max(1, Math.ceil(drawH * this.dpr));
			const c = this.canvas;
			if (c.width !== pxW || c.height !== pxH) {
				c.width = pxW;
				c.height = pxH;
				this.dirty = true;
			}
			c.style.cssText = `position:absolute;pointer-events:none;width:${drawW}px;height:${drawH}px;left:${-(drawW - cssW) / 2}px;top:${-(drawH - cssH) / 2}px`;
		}
		update(n) {
			if (this.dead) return;
			const was = this.o, next = clean(was, n);
			if (!this.queued && Object.keys(next).every((k) => next[k] === was[k])) return;
			this.o = next;
			this.track();
			if (next.shape !== was.shape) {
				this.from = null;
				this.queued = null;
			}
			if (next.still || reduced.matches) {
				this.from = null;
				this.queued = null;
				this.turning = 0;
			} else if (next.state !== was.state || this.queued) {
				if (this.from !== null) {
					this.queued = n.state ? next.state : this.queued;
					next.state = was.state;
				} else if (next.state !== was.state && next.shape === was.shape && this.canvas) {
					this.from = was.state;
					this.began = 0;
					this.turning = 0;
				}
			}
			this.dirty = true;
			this.lay();
			wake();
		}
		turn() {
			if (this.dead || !this.canvas || this.o.still || reduced.matches || this.busy) return;
			this.turning = -1;
			this.dirty = true;
			wake();
		}
		redraw() {
			this.dirty = true;
			if (this.canvas && reduced.matches) {
				this.from = null;
				this.turning = 0;
				this.queued = null;
			}
			this.lay();
		}
		coarse() {
			return this.o.size * this.dpr < 260;
		}
		waiting() {
			return !!this.canvas && this.dirty && !hasMesh(bodyOf(this.o.shape, this.o.state).form, this.coarse());
		}
		build() {
			meshes(bodyOf(this.o.shape, this.o.state).form, this.coarse());
		}
		gaze(now) {
			const dt = this.stepped ? (now - this.stepped) / 1e3 : 0;
			this.stepped = now;
			if (!this.following) return void 0;
			const rect = pointer && this.host.getBoundingClientRect(), eyes = bodyOf(this.o.shape, this.o.state).form.eyes;
			const step = followStep(this.eye, rect && rect.width ? pointerGaze(pointer, rect, {
				x: eyes.x / 100,
				y: eyes.y / 100
			}) : null, dt, reduced.matches);
			this.eye = step.state;
			this.chasing = step.moving;
			return followGaze(this.eye);
		}
		shot(now) {
			if (!this.canvas) return null;
			if (this.rescaled()) {
				this.lay();
				this.dirty = true;
			}
			const o = this.o;
			if (!this.visible) return null;
			if (this.stamp) this.clock += Math.min(now - this.stamp, 100);
			this.stamp = now;
			if (this.turning < 0) this.turning = this.clock;
			const moving = this.live(o.state), active = this.busy || this.chasing;
			if (!moving && !this.dirty && !active) return null;
			if (!this.dirty && !this.busy && o.size < 128 && now - this.last < 30) return null;
			this.last = now;
			this.dirty = false;
			const time = this.clock / 1e3, own = bodyOf(o.shape, o.state), form = own.form, pal = paletteOf(o.color, lookOf(o.dark)), f = frameOf(own), seed = hashString(ownOf(o.shape).form.id + o.color), gaze = this.gaze(now);
			let p = poseOf(o.state, form, f, time, seed, !moving, gaze);
			const s = {
				form,
				tilt: form.tilt ?? 0,
				eyes: form.eyes,
				frame: f,
				pose: p,
				palette: pal,
				lit: false,
				px: Math.max(this.canvas.width, this.canvas.height),
				coarse: this.coarse(),
				target: this.ctx
			};
			if (this.from !== null) {
				if (!this.began) this.began = this.clock;
				const u = (this.clock - this.began) / MORPH_MS;
				if (u >= 1) {
					this.from = null;
					this.dirty = true;
					const q = this.queued;
					this.queued = null;
					if (q && q !== o.state) queueMicrotask(() => this.update({ state: q }));
				} else {
					const was = bodyOf(o.shape, this.from), a = was.form, fa = frameOf(was), k = ease((u - .12) / .7), roles = (x) => x.groups.map((g) => pal[g.role].map((v) => v / 255));
					p = mixPose(poseOf(this.from, a, fa, time, seed, !this.live(this.from), gaze), p, k);
					p.yaw += Math.PI * 2 * ease(u);
					const hop = S(Math.PI * u);
					p.y -= 6 * hop;
					p.sx *= 1 - .05 * hop;
					setEyeTilt(lerp(a.tilt ?? 0, form.tilt ?? 0, k));
					drawShots([{
						...s,
						mesh: morphMesh(a, form, k, roles(a), roles(form)),
						tilt: 0,
						eyes: mixEyes(a.eyes, form.eyes, k),
						frame: {
							x: lerp(fa.x, f.x, k),
							y: lerp(fa.y, f.y, k),
							size: lerp(fa.size, f.size, k)
						},
						pose: p
					}]);
					return null;
				}
			}
			if (this.turning) {
				const u = (this.clock - this.turning) / TURN_MS;
				if (u >= 1) this.turning = 0;
				else p.yaw = RESTS[o.state].yaw + turnAngle(Math.max(0, u));
			}
			return s;
		}
		destroy() {
			if (this.dead) return;
			this.dead = true;
			if (this.following) follow(false);
			this.tree?.disconnect();
			this.tree = null;
			faces.delete(this);
			byHost.delete(this.host);
			watch.unobserve(this.host);
			resizer?.unobserve(this.host);
			if (this.canvas) this.canvas.width = this.canvas.height = 0;
			this.canvas = this.ctx = null;
			this.host.replaceChildren();
			this.host.classList.remove("cstl-face");
			[this.host.style.width, this.host.style.height] = this.size0;
			if (!faces.size) {
				watch.disconnect();
				watch = null;
				resizer?.disconnect();
				resizer = null;
				releaseSoon();
				listen(false);
				cancelAnimationFrame(raf);
				raf = 0;
			}
		}
	};
	function wake() {
		if (!raf && isPageVisible() && [...faces].some((f) => f.visible)) raf = requestAnimationFrame(tick);
	}
	function tick(now) {
		raf = 0;
		const shots = [];
		let go = false, building = 0;
		for (const f of faces) {
			if (!f.visible) continue;
			if (f.waiting()) {
				if (building > 10) {
					go = true;
					continue;
				}
				const b = performance.now();
				f.build();
				building += performance.now() - b;
			}
			const s = f.shot(now);
			if (s) shots.push(s);
			if (f.running) go = true;
		}
		drawShots(shots);
		if (go) wake();
	}
	const CURSOR_CSS = `:where(.cstl-face){position:relative;display:inline-block;flex:none;vertical-align:middle}
.cstl-cur{position:absolute;left:0;top:0;width:0;height:0;--c:var(--sf,#A56CC1)}.cstl-cur svg{position:absolute;overflow:visible;transform-origin:0 0;filter:drop-shadow(0 1.5px 2px rgb(0 0 0/.28))}.cstl-cur .cstl-b{fill:var(--c)}.cstl-o1{fill:none;stroke:rgb(20 22 34/.62);stroke-linejoin:round}.cstl-o2{fill:none;stroke:#fff;stroke-linejoin:round}
.cstl-ring{box-sizing:border-box;position:absolute;left:-14px;top:-14px;width:28px;height:28px;border-radius:50%;border:2px solid #c49234;opacity:0}.cstl-click .cstl-ring{opacity:.7;transform:scale(1.15)}.cstl-click svg{transform:scale(.88)}.cstl-think svg{transform:rotate(-4.5deg)}.cstl-warn{--c:#CD7C5C!important}
.cstl-pop svg{animation:cstl-pop .24s cubic-bezier(.34,1.45,.64,1)}.cstl-pop .cstl-ring{animation:cstl-rip .34s cubic-bezier(.16,1,.3,1)}@keyframes cstl-pop{22%{transform:scale(.88)}62%{transform:scale(1.12)}}@keyframes cstl-rip{0%{transform:scale(.28);opacity:.82}100%{transform:scale(2.1);opacity:0}}
@media(prefers-reduced-motion:reduce){.cstl-pop svg,.cstl-pop .cstl-ring{animation:none}}`;
	const MODES = {
		move: "",
		click: " cstl-click",
		think: " cstl-think",
		warn: " cstl-warn",
		done: " cstl-done",
		err: " cstl-warn cstl-err"
	};
	let tip = null;
	function cursorHtml(size = 32, mode = "move") {
		const s = shapeOf("starfall"), [tx, ty] = tip ??= flattenPath(parsePath(s.path)).flat().reduce((a, p) => p[0] + p[1] < a[0] + a[1] ? p : a);
		const k = size / s.box.size, simple = size <= 28, think = mode === "think";
		const w = s.eye.w * (simple ? 1.45 : 1.12), h = s.eye.h * (simple ? 1.02 : 1), sp = s.eyes.spacing * (simple ? 1.22 : 1.06), ex = s.eyes.x - 6, ey = s.eyes.y;
		const eyes = [-1, 1].map((q) => {
			if (mode === "done") return `<path d="M${n2(ex + q * sp / 2 - w * .75)} ${n2(ey + h * .14)}q${n2(w * .75)} ${n2(-h * .5)} ${n2(w * 1.5)} 0" fill="none" stroke="#151515" stroke-width="${n2(w * .62)}" stroke-linecap="round"/>`;
			const hh = think ? h * (q < 0 ? .72 : .5) : h;
			return `<rect x="${n2(ex + q * sp / 2 - w / 2)}" y="${n2(ey - hh / 2)}" width="${n2(w)}" height="${n2(hh)}" rx="${n2(w / 2)}" fill="#151515"/>`;
		}).join("");
		return `<span class="cstl-cur${MODES[mode] ?? ""}" aria-hidden="true"><i class="cstl-ring"></i><svg style="left:0;top:0;width:${size}px;height:${size}px" viewBox="${n2(tx)} ${n2(ty)} ${s.box.size} ${s.box.size}"><path class="cstl-o1" d="${s.path}" stroke-width="${n2(4.6 / k)}"/><path class="cstl-o2" d="${s.path}" stroke-width="${n2(3 / k)}"/><path class="cstl-b" d="${s.path}"/>${eyes}</svg></span>`;
	}
	const style = document.createElement("style");
	style.textContent = CURSOR_CSS;
	(document.head ?? document.documentElement).prepend(style);
	const BOT_COLORS = [
		["갈색", "#AC8560"],
		["파랑", "#6E7BF2"],
		["금색", "#E9C46A"],
		["초록", "#4FA37A"],
		["다홍", "#E0705A"],
		["보라", "#A56CC1"],
		["하늘", "#3E9FBF"],
		["분홍", "#D66A94"],
		["회갈", "#7B766C"],
		["올리브", "#6E8210"],
		["호박", "#B45C03"],
		["코발트", "#0C7DC3"],
		["자주", "#A55D7A"],
		["청록", "#1D878C"],
		["라벤더", "#7271A5"],
		["크림슨", "#C4473F"],
		["황토", "#9A7B0A"],
		["연두", "#8FAE3C"],
		["인디고", "#4A62B8"],
		["마젠타", "#B0509E"],
		["코코아", "#8A5A44"],
		["슬레이트", "#5B7F95"]
	];
	function eyeContrast(hex) {
		const m = /^#([0-9a-f]{6})$/i.exec(String(hex || "").trim());
		if (!m) return "#151515";
		const n = m[1];
		const [r, g, b] = [0, 2, 4].map((i) => {
			const v = parseInt(n.slice(i, i + 2), 16) / 255;
			return v <= .03928 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4;
		});
		const lum = .2126 * r + .7152 * g + .0722 * b;
		return lum < .18 ? "#fafaff" : "#151515";
	}
	function iconSvg(id, color) {
		const s = shapesById.get(id) || BOT_SHAPES[0];
		const fill = color || "#AC8560";
		const ink = eyeContrast(fill);
		const b = s.box || { x: 8, y: 8, size: 84 };
		const e = s.eyes || { x: 50, y: 46, spacing: 16 };
		const ey = s.eye || { w: 6.4, h: 16 };
		const lx = (e.x - e.spacing / 2 - ey.w / 2).toFixed(2);
		const rx = (e.x + e.spacing / 2 - ey.w / 2).toFixed(2);
		const y = (e.y - ey.h / 2).toFixed(2);
		const r = (ey.w / 2).toFixed(2);
		return `<svg viewBox="${b.x} ${b.y} ${b.size} ${b.size}" aria-hidden="true"><path d="${s.path}" fill="${fill}"/><rect x="${lx}" y="${y}" width="${ey.w}" height="${ey.h}" rx="${r}" fill="${ink}"/><rect x="${rx}" y="${y}" width="${ey.w}" height="${ey.h}" rx="${r}" fill="${ink}"/></svg>`;
	}
	window.BotFace = {
		STATES: [...STATES],
		colors: BOT_COLORS.map(([name, hex]) => [name, hex]),
		shapes: BOT_SHAPES.map((s) => ({
			id: s.id,
			name: s.name
		})),
		iconSvg,
		mount(host, options = {}) {
			byHost.get(host)?.destroy();
			const f = new Face(host, options);
			return {
				update: (n = {}) => f.update(n),
				turn: () => f.turn(),
				destroy: () => f.destroy()
			};
		},
		still(shape, color, size) {
			const c = document.createElement("canvas");
			c.className = "cstl-still";
			c.setAttribute("aria-hidden", "true");
			stillArgs.set(c, clean(DEFAULTS, {
				shape,
				color,
				size,
				still: true
			}));
			paintStill(c);
			return c;
		},
		stateForPhase: (phase) => Object.hasOwn(PHASE_STATE, phase) ? PHASE_STATE[phase] : "own",
		setVisible,
		cursorHtml,
		redrawAll,
		stats: () => ({
			faces: faces.size,
			running: [...faces].filter((f) => isPageVisible() && f.running).length,
			raf: raf ? 1 : 0
		})
	};

})();